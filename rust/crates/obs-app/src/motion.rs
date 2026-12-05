//! Motion design commun : ouverture des menus, listes déroulantes,
//! fenêtres et boîtes en glissé (le fondu vient d'egui), apparition des
//! fenêtres séparées (Filtres, Propriétés audio avancées, docks détachés)
//! en fondu, lignes nouvelles (chat, activité) qui glissent en place.

use crate::theme::appear;
use eframe::egui::{self, AreaState, Order, emath::TSTransform};
use std::time::Instant;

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
        let t = appear((now - at) as f32);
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
    let t = appear((now - start) as f32);
    if t < 1.0 {
        ui.multiply_opacity(t);
        ctx.request_repaint();
    }
}

/// Dessine `add_contents` atténué de `opacity` puis décale ce qu'il a peint
/// de `offset` ; la place prise dans la mise en page ne bouge pas.
pub fn shifted<R>(
    ui: &mut egui::Ui,
    offset: egui::Vec2,
    opacity: f32,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    shifted_rect(ui, offset, opacity, add_contents).0
}

/// Comme [`shifted`], avec la place prise dans la mise en page.
pub fn shifted_rect<R>(
    ui: &mut egui::Ui,
    offset: egui::Vec2,
    opacity: f32,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> (R, egui::Rect) {
    let layer = ui.layer_id();
    let start = ui.ctx().graphics_mut(|g| g.entry(layer).next_idx());
    let inner = ui.scope(|ui| {
        if opacity < 1.0 {
            ui.multiply_opacity(opacity);
        }
        add_contents(ui)
    });
    let (r, rect) = (inner.inner, inner.response.rect);
    if offset != egui::Vec2::ZERO {
        ui.ctx().graphics_mut(|g| {
            let list = g.entry(layer);
            let end = list.next_idx();
            list.transform_range(start, end, TSTransform::from_translation(offset));
        });
    }
    (r, rect)
}

/// Arrivée d'une ligne il y a `age` secondes : décalage horizontal et
/// opacité (glisse de 14 points depuis la gauche).
pub fn arrival(age: Option<f32>) -> (egui::Vec2, f32) {
    match age {
        Some(a) => {
            let t = appear(a);
            (egui::vec2(-14.0 * (1.0 - t), 0.0), t)
        }
        None => (egui::Vec2::ZERO, 1.0),
    }
}

/// Une valeur affichée qui change (texte de la barre d'état) : la nouvelle
/// entre en fondu en montant, l'ancienne s'efface.
#[derive(Debug)]
pub struct Crossfade<T> {
    shown: Option<T>,
    at: Option<Instant>,
    leaving: Option<(T, Instant)>,
}

impl<T> Default for Crossfade<T> {
    fn default() -> Self {
        Self { shown: None, at: None, leaving: None }
    }
}

impl<T: Clone + PartialEq> Crossfade<T> {
    /// Valeur présente et sa progression d'entrée, valeur qui part et son
    /// opacité restante.
    #[allow(clippy::type_complexity)]
    pub fn update(&mut self, now: Option<T>) -> (Option<(T, f32)>, Option<(T, f32)>) {
        // Au premier appel, ce qui est déjà là est posé sans animation.
        let first = self.at.is_none();
        if first {
            self.at = Some(Instant::now() - std::time::Duration::from_secs(1));
        }
        if now != self.shown {
            if let Some(old) = self.shown.take() {
                self.leaving = Some((old, Instant::now()));
            }
            if !first {
                self.at = Some(Instant::now());
            }
            self.shown = now;
        }
        let enter = self.shown.clone().map(|v| (v, appear(self.at.map_or(1.0, |a| a.elapsed().as_secs_f32()))));
        let leave = self.leaving.as_ref().and_then(|(v, at)| {
            let t = 1.0 - appear(at.elapsed().as_secs_f32());
            (t > 0.0).then(|| (v.clone(), t))
        });
        if leave.is_none() {
            self.leaving = None;
        }
        (enter, leave)
    }
}

#[cfg(test)]
mod tests {
    use super::Crossfade;

    #[test]
    fn etat_qui_change_en_fondu() {
        let mut f = Crossfade::default();
        // Rien au départ, puis une première valeur : elle entre en fondu.
        assert_eq!(f.update(None), (None, None));
        let (enter, leave) = f.update(Some(1));
        assert!(enter.is_some_and(|(v, t)| v == 1 && t < 0.5) && leave.is_none());
        // Une autre valeur : la précédente part, presque encore opaque.
        let (enter, leave) = f.update(Some(2));
        assert_eq!(enter.map(|(v, _)| v), Some(2));
        assert!(leave.is_some_and(|(v, t)| v == 1 && t > 0.5));
        std::thread::sleep(std::time::Duration::from_millis(300));
        let (enter, leave) = f.update(Some(2));
        assert_eq!(enter, Some((2, 1.0)));
        assert_eq!(leave, None);
    }
}
