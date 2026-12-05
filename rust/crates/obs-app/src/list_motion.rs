//! Listes animées (Scènes, Sources) : chaque ligne garde la position où
//! elle est dessinée et glisse vers sa nouvelle place (ajout, suppression,
//! déplacement, groupe replié), une ligne nouvelle entre en fondu, et la
//! sélection est un seul surlignage qui glisse d'une ligne à l'autre.
//! Seul le dessin bouge : les zones cliquables restent à leur vraie place.

use crate::theme::*;
use eframe::egui::{self, Rect, Shape, Stroke, layers::ShapeIdx};
use std::collections::{HashMap, HashSet};

/// Durée d'un déplacement de ligne et du glissé de la sélection.
const MOVE_TIME: f32 = 0.18;

/// Valeur qui va de `from` à `to` à partir de l'instant `at`.
#[derive(Clone, Copy, Debug, Default)]
struct Tween {
    from: f32,
    to: f32,
    at: f64,
}

impl Tween {
    fn at_rest(v: f32, now: f64) -> Self {
        Self { from: v, to: v, at: now }
    }

    fn value(&self, now: f64, dur: f32) -> f32 {
        if dur <= 0.0 {
            return self.to;
        }
        let t = ease_out(((now - self.at) as f32 / dur).clamp(0.0, 1.0));
        self.from + (self.to - self.from) * t
    }

    fn retarget(&mut self, to: f32, now: f64, dur: f32) {
        if to != self.to {
            self.from = self.value(now, dur);
            self.to = to;
            self.at = now;
        }
    }

    fn moving(&self, now: f64, dur: f32) -> bool {
        dur > 0.0 && now - self.at < f64::from(dur) && self.from != self.to
    }
}

#[derive(Clone, Debug, Default)]
struct RowState {
    y: Tween,
    /// Arrivée (ligne nouvelle dans une liste déjà affichée).
    born: Option<f64>,
}

#[derive(Clone, Debug, Default)]
struct State {
    rows: HashMap<String, RowState>,
    populated: bool,
    glide_top: Tween,
    glide_h: Tween,
    glide_alpha: Tween,
}

/// Drapeau lu par `row_ex` : dans une liste animée, il ne peint pas la
/// sélection lui-même.
fn flag_id() -> egui::Id {
    egui::Id::unique("liste-animee-active")
}

pub fn gliding(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(flag_id())).unwrap_or(false)
}

pub struct ListMotion {
    id: egui::Id,
    state: State,
    origin: f32,
    now: f64,
    seen: HashSet<String>,
    slot: ShapeIdx,
    selected: Option<(f32, f32)>,
    x: egui::Rangef,
}

impl ListMotion {
    /// À appeler dans le contenu de la liste, avant la première ligne.
    pub fn begin(ui: &mut egui::Ui, name: &str) -> Self {
        let id = egui::Id::unique(("liste-animee", name));
        let state = ui.data(|d| d.get_temp::<State>(id)).unwrap_or_default();
        ui.data_mut(|d| d.insert_temp(flag_id(), true));
        Self {
            id,
            state,
            origin: ui.cursor().top(),
            now: ui.input(|i| i.time),
            seen: HashSet::new(),
            slot: ui.painter().add(Shape::Noop),
            selected: None,
            x: ui.max_rect().x_range(),
        }
    }

    /// Une ligne de la liste, repérée par `key`.
    pub fn row<R>(&mut self, ui: &mut egui::Ui, key: &str, selected: bool, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
        let rel = ui.cursor().top() - self.origin;
        let dur = motion_time(MOVE_TIME);
        let (now, populated) = (self.now, self.state.populated);
        self.seen.insert(key.to_owned());
        let st = self
            .state
            .rows
            .entry(key.to_owned())
            .or_insert_with(|| RowState { y: Tween::at_rest(rel, now), born: populated.then_some(now) });
        st.y.retarget(rel, now, dur);
        let shown = st.y.value(now, dur);
        let mut offset = egui::vec2(0.0, shown - rel);
        let mut opacity = 1.0;
        if let Some(b) = st.born {
            let (o, t) = crate::motion::arrival(Some((now - b) as f32));
            offset += o;
            opacity = t;
            if t >= 1.0 {
                st.born = None;
            }
        }
        let animating = st.y.moving(now, dur) || st.born.is_some();
        let (r, rect) = crate::motion::shifted_rect(ui, offset, opacity, add);
        if selected {
            self.selected = Some((shown, rect.height().max(1.0)));
        }
        if animating {
            ui.ctx().request_repaint();
        }
        r
    }

    /// Après la dernière ligne : oublie les lignes parties et peint la
    /// sélection, sous les lignes.
    pub fn end(mut self, ui: &mut egui::Ui) {
        ui.data_mut(|d| d.insert_temp(flag_id(), false));
        let (now, dur) = (self.now, motion_time(MOVE_TIME));
        let seen = std::mem::take(&mut self.seen);
        self.state.rows.retain(|k, _| seen.contains(k));
        self.state.populated = true;
        let s = &mut self.state;
        let visible = s.glide_alpha.value(now, dur) > 0.01;
        match self.selected {
            // Rien n'était choisi : la sélection apparaît sur place.
            Some((top, h)) if !visible => {
                s.glide_top = Tween::at_rest(top, now);
                s.glide_h = Tween::at_rest(h, now);
                s.glide_alpha.retarget(1.0, now, dur);
            }
            Some((top, h)) => {
                s.glide_top.retarget(top, now, dur);
                s.glide_h.retarget(h, now, dur);
                s.glide_alpha.retarget(1.0, now, dur);
            }
            None => s.glide_alpha.retarget(0.0, now, dur),
        }
        let a = s.glide_alpha.value(now, dur);
        if a > 0.0 {
            let top = self.origin + s.glide_top.value(now, dur);
            let rect = Rect::from_x_y_ranges(self.x, top..=top + s.glide_h.value(now, dur));
            let shape = egui::epaint::RectShape::new(
                rect,
                2.0,
                PRIMARY().gamma_multiply(a),
                Stroke::new(1.0, ACCENT().gamma_multiply(a)),
                egui::StrokeKind::Inside,
            );
            ui.painter().set(self.slot, Shape::Rect(shape));
        }
        if s.glide_top.moving(now, dur) || s.glide_h.moving(now, dur) || s.glide_alpha.moving(now, dur) {
            ui.ctx().request_repaint();
        }
        let id = self.id;
        let state = self.state;
        ui.data_mut(|d| d.insert_temp(id, state));
    }
}

#[cfg(test)]
mod tests {
    use super::Tween;

    #[test]
    fn interpolation_reprise_en_cours_de_route() {
        let mut t = Tween::at_rest(0.0, 0.0);
        t.retarget(100.0, 0.0, 0.2);
        let mid = t.value(0.1, 0.2);
        assert!(mid > 50.0 && mid < 100.0, "{mid}");
        // Nouvelle cible en route : on repart d'où l'on est, sans saut.
        t.retarget(0.0, 0.1, 0.2);
        assert_eq!(t.value(0.1, 0.2), mid);
        assert_eq!(t.value(0.5, 0.2), 0.0);
        assert!(!t.moving(0.5, 0.2));
        // Animations réduites : la cible tout de suite.
        assert_eq!(t.value(0.1, 0.0), 0.0);
    }
}
