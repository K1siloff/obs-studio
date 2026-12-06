//! Mise à l'échelle et zoom de l'aperçu, comme OBS : adapter à la fenêtre,
//! canevas (100 %), sortie, agrandir, réduire, réinitialiser
//! (`OBSBasicPreview::SetScalingLevel`, `ClampScrollingOffsets`,
//! `OBSBasic::ResizePreview`). Espace maintenu : la molette zoome et le
//! glisser déplace la vue. Les calculs se font en pixels de l'écran, comme
//! OBS, puis sont rendus en points pour egui.

use crate::App;
use crate::theme::*;
use eframe::egui::{self, Pos2, Rect, Sense, Vec2};
use egui_phosphor::regular as icon;

/// `MAX_SCALING_LEVEL`
pub const MAX_LEVEL: i32 = 32;
/// `MAX_SCALING_AMOUNT`
const MAX_AMOUNT: f32 = 8.0;
/// Marge autour de l'aperçu (`PREVIEW_EDGE_SIZE`).
pub const EDGE: i32 = 10;

/// `ZOOM_SENSITIVITY` : 8^(1/32), chaque cran multiplie l'échelle par ~1,067.
pub fn sensitivity() -> f32 {
    MAX_AMOUNT.powf(1.0 / MAX_LEVEL as f32)
}

/// `GetScaleAndCenterPos` : l'échelle qui fait tenir le canevas dans la
/// fenêtre, centrée, en pixels entiers.
pub fn fit(base: (i32, i32), window: (i32, i32)) -> (i32, i32, f32) {
    let window_aspect = f64::from(window.0) / f64::from(window.1);
    let base_aspect = f64::from(base.0) / f64::from(base.1);
    let (scale, cx, cy) = if window_aspect > base_aspect {
        (window.1 as f32 / base.1 as f32, (f64::from(window.1) * base_aspect) as i32, window.1)
    } else {
        (window.0 as f32 / base.0 as f32, window.0, (window.0 as f32 / base_aspect as f32) as i32)
    };
    (window.0 / 2 - cx / 2, window.1 / 2 - cy / 2, scale)
}

/// `GetCenterPosFromFixedScale`
fn fixed_center(base: (i32, i32), window: (i32, i32), scale: f32) -> (i32, i32) {
    (((window.0 as f32 - base.0 as f32 * scale) / 2.0) as i32, ((window.1 as f32 - base.1 as f32 * scale) / 2.0) as i32)
}

/// L'état de l'aperçu : échelle libre (adaptée à la fenêtre) ou fixe, avec
/// son cran de zoom et le décalage de défilement (pixels).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviewZoom {
    pub fixed: bool,
    pub level: i32,
    pub amount: f32,
    pub scroll: (f32, f32),
    /// Course des barres de défilement et taille de la vue (pixels), du
    /// dernier dessin.
    pub range: (f32, f32),
    pub view: (f32, f32),
}

impl Default for PreviewZoom {
    fn default() -> Self {
        Self { fixed: false, level: 0, amount: 1.0, scroll: (0.0, 0.0), range: (0.0, 0.0), view: (0.0, 0.0) }
    }
}

/// Le choix de la liste « Mise à l'échelle de l'aperçu ».
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScaleMode {
    Window,
    Canvas,
    Output,
}

impl PreviewZoom {
    /// `SetScalingAmount`
    pub fn set_amount(&mut self, amount: f32) {
        self.scroll.0 *= amount / self.amount;
        self.scroll.1 *= amount / self.amount;
        if self.amount == amount {
            return;
        }
        self.amount = amount;
        if !self.fixed {
            self.level = (amount.ln() / sensitivity().ln()).round() as i32;
        }
    }

    /// `SetScalingLevel`
    pub fn set_level(&mut self, level: i32) {
        let level = level.clamp(-MAX_LEVEL, MAX_LEVEL);
        let amount = sensitivity().powf(level as f32);
        self.level = level;
        self.set_amount(amount);
    }

    /// `increaseScalingLevel`
    pub fn zoom_in(&mut self) {
        self.fixed = true;
        self.set_level(self.level + 1);
    }

    /// `decreaseScalingLevel`
    pub fn zoom_out(&mut self) {
        self.fixed = true;
        self.set_level(self.level - 1);
    }

    /// `resetScalingLevel`
    pub fn reset(&mut self) {
        self.set_level(0);
        self.scroll = (0.0, 0.0);
    }

    /// `setPreviewScalingWindow`, `…Canvas`, `…Output`.
    pub fn set_mode(&mut self, mode: ScaleMode, base_cx: u32, output_cx: u32) {
        match mode {
            ScaleMode::Window => {
                self.fixed = false;
                self.scroll = (0.0, 0.0);
            }
            ScaleMode::Canvas => {
                self.fixed = true;
                self.set_level(0);
            }
            ScaleMode::Output => {
                self.fixed = true;
                let amount = output_cx as f32 / base_cx as f32;
                let level = (amount.ln() / sensitivity().ln()).round() as i32;
                self.level = level.clamp(-MAX_LEVEL, MAX_LEVEL);
                self.set_amount(amount);
            }
        }
    }

    /// Le choix coché (`UpdatePreviewScalingMenu`) ; `None` : zoom manuel.
    pub fn mode(&self, base_cx: u32, output_cx: u32) -> Option<ScaleMode> {
        if !self.fixed {
            Some(ScaleMode::Window)
        } else if self.amount == 1.0 {
            Some(ScaleMode::Canvas)
        } else if self.amount == output_cx as f32 / base_cx as f32 {
            Some(ScaleMode::Output)
        } else {
            None
        }
    }

    /// `ClampScrollingOffsets` : renvoie la course de chaque axe.
    pub fn clamp_scroll(&mut self, base: (u32, u32), target: (f32, f32)) -> (f32, f32) {
        let half = |b: u32, t: f32| ((b as f32 * self.amount - t) * 0.5).max(0.0) + t / 2.0;
        let (ox, oy) = (half(base.0, target.0), half(base.1, target.1));
        self.scroll.0 = self.scroll.0.clamp(-ox, ox);
        self.scroll.1 = self.scroll.1.clamp(-oy, oy);
        (ox, oy)
    }

    /// `ResizePreview` : position du canevas dans la vue (pixels, marge
    /// comprise) et échelle.
    pub fn layout(&mut self, base: (u32, u32), view: (i32, i32)) -> (f32, f32, f32) {
        let b = (base.0.max(1) as i32, base.1.max(1) as i32);
        let w = ((view.0 - EDGE * 2).max(1), (view.1 - EDGE * 2).max(1));
        self.view = (view.0 as f32, view.1 as f32);
        self.range = (0.0, 0.0);
        let (x, y, scale) = if self.fixed {
            let scale = self.amount;
            self.range = self.clamp_scroll(base, self.view);
            let (x, y) = fixed_center(b, w, scale);
            // `previewX` est un entier : le décalage y est tronqué.
            ((x as f32 + self.scroll.0) as i32, (y as f32 + self.scroll.1) as i32, scale)
        } else {
            fit(b, w)
        };
        self.set_amount(scale);
        ((x + EDGE) as f32, (y + EDGE) as f32, scale)
    }

    /// `OBSPreviewScalingLabel` : pourcentage tronqué.
    pub fn percent(&self) -> String {
        format!("{}%", (100.0 * self.amount).floor())
    }
}

impl App {
    /// Le sous-menu « Mise à l'échelle de l'aperçu » (menu Édition et menu
    /// de l'aperçu).
    pub(crate) fn scaling_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("Mise à l'échelle de l'aperçu", |ui| {
            ui.set_min_width(220.0);
            let (base, output) = self.video_sizes();
            let checked = self.zoom.mode(base.0, output.0);
            let mut pick = None;
            if ui.radio(checked == Some(ScaleMode::Window), "Adapter à la fenêtre").clicked() {
                pick = Some(ScaleMode::Window);
            }
            if ui.radio(checked == Some(ScaleMode::Canvas), format!("Canevas ({}x{})", base.0, base.1)).clicked() {
                pick = Some(ScaleMode::Canvas);
            }
            // La sortie n'est proposée que si elle diffère du canevas.
            if output != base
                && ui.radio(checked == Some(ScaleMode::Output), format!("Sortie ({}x{})", output.0, output.1)).clicked()
            {
                pick = Some(ScaleMode::Output);
            }
            if let Some(m) = pick {
                self.zoom.set_mode(m, base.0, output.0);
                ui.close();
            }
            ui.separator();
            let z = self.zoom;
            if ui.add_enabled(!z.fixed || z.level < MAX_LEVEL, egui::Button::new("Agrandir")).clicked() {
                self.zoom.zoom_in();
            }
            if ui.add_enabled(!z.fixed || z.level > -MAX_LEVEL, egui::Button::new("Réduire")).clicked() {
                self.zoom.zoom_out();
            }
            if ui.add_enabled(z.fixed && z.level != 0, egui::Button::new("Réinitialiser le zoom")).clicked() {
                self.zoom.reset();
            }
        });
    }

    /// Canevas et sortie du profil (le canevas de la collection à défaut).
    pub(crate) fn video_sizes(&self) -> ((u32, u32), (u32, u32)) {
        let base = match &self.loaded {
            Ok(l) => (l.base.width, l.base.height),
            Err(_) => (1920, 1080),
        };
        let output = self.profile.as_ref().map_or(base, |p| p.output);
        // Scène du canevas vertical : sa taille, sans mise à l'échelle.
        if let Ok(l) = &self.loaded
            && let Some((c, _)) = l.canvas_of(&self.scene)
        {
            return ((c.size.width, c.size.height), (c.size.width, c.size.height));
        }
        (base, output)
    }

    /// La barre sous l'aperçu : réduire, pourcentage, agrandir, liste de
    /// mise à l'échelle, puis la barre de défilement horizontale ; la
    /// verticale longe l'aperçu à droite (`previewXContainer`).
    pub(crate) fn zoom_bar(&mut self, ui: &mut egui::Ui, rect: Rect, side: Rect) {
        let (base, output) = self.video_sizes();
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect.shrink2(Vec2::new(8.0, 0.0)))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        let ui = &mut child;
        ui.spacing_mut().item_spacing.x = 4.0;
        let z = self.zoom;
        let out = ui
            .add_enabled_ui(!(z.fixed && z.level <= -MAX_LEVEL), |ui| {
                crate::widgets::icon_button(ui, icon::MINUS, ICON(), "Réduire")
            })
            .inner;
        if out.clicked() {
            self.zoom.zoom_out();
        }
        ui.add_sized(
            Vec2::new(46.0, 20.0),
            egui::Label::new(egui::RichText::new(self.zoom.percent()).size(12.0).color(PARAGRAPH())),
        );
        let inn = ui
            .add_enabled_ui(!(z.fixed && z.level >= MAX_LEVEL), |ui| {
                crate::widgets::icon_button(ui, icon::PLUS, ICON(), "Agrandir")
            })
            .inner;
        if inn.clicked() {
            self.zoom.zoom_in();
        }
        ui.add_space(4.0);
        let mode = self.zoom.mode(base.0, output.0);
        let label = |m: ScaleMode| match m {
            ScaleMode::Window => "Adapter à la fenêtre".to_owned(),
            ScaleMode::Canvas => format!("Canevas ({}x{})", base.0, base.1),
            ScaleMode::Output => format!("Sortie ({}x{})", output.0, output.1),
        };
        // Zoom manuel : la liste montre la taille obtenue (`UpdateScaledText`).
        let shown = mode.map_or_else(
            || {
                format!(
                    "Mise à l’échelle ({}x{})",
                    (base.0 as f32 * self.zoom.amount).floor(),
                    (base.1 as f32 * self.zoom.amount).floor()
                )
            },
            label,
        );
        let mut pick = None;
        egui::ComboBox::from_id_salt("echelle-apercu").width(190.0).selected_text(shown).show_ui(ui, |ui| {
            let mut modes = vec![ScaleMode::Window, ScaleMode::Canvas];
            if output != base {
                modes.push(ScaleMode::Output);
            }
            for m in modes {
                if ui.selectable_label(mode == Some(m), label(m)).clicked() {
                    pick = Some(m);
                }
            }
        });
        if let Some(m) = pick {
            self.zoom.set_mode(m, base.0, output.0);
        }
        // Barres de défilement, actives seulement à échelle fixe.
        let z = self.zoom;
        let x_track = Rect::from_min_max(
            Pos2::new(ui.cursor().left() + 12.0, rect.center().y - 4.0),
            Pos2::new(rect.right() - 8.0, rect.center().y + 4.0),
        );
        if let Some(v) = scrollbar(ui, x_track, "defil-x", z.fixed, -z.scroll.0, z.range.0, z.view.0, z.amount, true) {
            self.zoom.scroll.0 = -v;
        }
        let y_track = Rect::from_min_max(
            Pos2::new(side.center().x - 4.0, side.top() + 8.0),
            Pos2::new(side.center().x + 4.0, side.bottom() - 8.0),
        );
        if let Some(v) = scrollbar(ui, y_track, "defil-y", z.fixed, -z.scroll.1, z.range.1, z.view.1, z.amount, false) {
            self.zoom.scroll.1 = -v;
        }
    }

    /// Espace maintenu sur l'aperçu à échelle fixe : la molette zoome, le
    /// glisser déplace la vue (`scrollMode`). Renvoie vrai quand la souris
    /// appartient au défilement.
    pub(crate) fn zoom_input(&mut self, ui: &egui::Ui, resp: &egui::Response) -> bool {
        if !self.zoom.fixed || !resp.hovered() && !resp.dragged() {
            return false;
        }
        let ctx = ui.ctx();
        if ctx.egui_wants_keyboard_input() || !ctx.input(|i| i.key_down(egui::Key::Space)) {
            return false;
        }
        // Un cran par événement de molette (`wheelEvent`).
        let steps: Vec<f32> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::MouseWheel { delta, .. } if delta.y != 0.0 => Some(delta.y),
                    _ => None,
                })
                .collect()
        });
        for d in steps {
            if d > 0.0 {
                self.zoom.zoom_in();
            } else {
                self.zoom.zoom_out();
            }
        }
        if resp.dragged_by(egui::PointerButton::Primary) {
            let d = resp.drag_delta() * ctx.pixels_per_point();
            self.zoom.scroll.0 += d.x;
            self.zoom.scroll.1 += d.y;
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        } else {
            ctx.set_cursor_icon(egui::CursorIcon::Grab);
        }
        true
    }
}

/// Une barre de défilement d'OBS : course `[-range, range]`, page
/// `view / min(échelle, 1)` (`UpdateXScrollBar`). Renvoie la nouvelle valeur
/// quand on la glisse.
#[allow(clippy::too_many_arguments)]
fn scrollbar(
    ui: &mut egui::Ui,
    track: Rect,
    id: &str,
    enabled: bool,
    value: f32,
    range: f32,
    view: f32,
    amount: f32,
    horizontal: bool,
) -> Option<f32> {
    let p = ui.painter();
    p.rect_filled(track, 4.0, BORDER().linear_multiply(0.6));
    if !enabled || range <= 0.0 {
        return None;
    }
    let page = view / amount.min(1.0);
    let total = 2.0 * range + page;
    let len = if horizontal { track.width() } else { track.height() };
    let thumb = (len * page / total).clamp(16.0, len);
    let free = len - thumb;
    let at = free * (value + range) / (2.0 * range);
    let r = if horizontal {
        Rect::from_min_size(Pos2::new(track.left() + at, track.top()), Vec2::new(thumb, track.height()))
    } else {
        Rect::from_min_size(Pos2::new(track.left(), track.top() + at), Vec2::new(track.width(), thumb))
    };
    let resp = ui.interact(r, ui.scope_id().with(id), Sense::drag());
    let fill = if resp.hovered() || resp.dragged() { ICON() } else { PARAGRAPH().linear_multiply(0.6) };
    ui.painter().rect_filled(r, 4.0, fill);
    if resp.dragged() && free > 0.0 {
        let d = if horizontal { resp.drag_delta().x } else { resp.drag_delta().y };
        return Some((value + d * 2.0 * range / free).clamp(-range, range));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crans_et_modes_comme_obs() {
        let mut z = PreviewZoom::default();
        // Fenêtre 1280x720 pour un canevas 1920x1080 : 2/3, cran -6.
        let (x, y, s) = z.layout((1920, 1080), (1300, 740));
        assert_eq!((x, y), (10.0, 10.0));
        assert!((s - 1280.0 / 1920.0).abs() < 1e-6);
        assert_eq!(z.level, (s.ln() / sensitivity().ln()).round() as i32);
        let from = z.level;
        z.zoom_in();
        assert!(z.fixed);
        assert_eq!(z.level, from + 1);
        assert_eq!(z.amount, sensitivity().powf((from + 1) as f32));
        z.reset();
        assert_eq!((z.level, z.amount, z.scroll), (0, 1.0, (0.0, 0.0)));
        assert_eq!(z.mode(1920, 1280), Some(ScaleMode::Canvas));
        z.set_mode(ScaleMode::Output, 1920, 1280);
        assert_eq!(z.mode(1920, 1280), Some(ScaleMode::Output));
        z.zoom_in();
        assert_eq!(z.mode(1920, 1280), None);
        for _ in 0..80 {
            z.zoom_in();
        }
        assert_eq!(z.level, MAX_LEVEL);
        assert!((z.amount - 8.0).abs() < 1e-4);
        z.set_mode(ScaleMode::Window, 1920, 1280);
        assert_eq!(z.mode(1920, 1280), Some(ScaleMode::Window));
        assert_eq!(z.percent(), "800%");
    }

    #[test]
    fn defilement_borne_et_proportionnel() {
        let mut z = PreviewZoom::default();
        z.set_mode(ScaleMode::Canvas, 1920, 1920);
        z.scroll = (5000.0, -5000.0);
        // Vue 1000x500 : (1920-1000)/2 + 500 = 960 ; (1080-500)/2 + 250 = 540.
        let r = z.clamp_scroll((1920, 1080), (1000.0, 500.0));
        assert_eq!(r, (960.0, 540.0));
        assert_eq!(z.scroll, (960.0, -540.0));
        // Le décalage suit le zoom (`SetScalingAmount`).
        z.scroll = (100.0, 0.0);
        z.zoom_in();
        assert!((z.scroll.0 - 100.0 * sensitivity()).abs() < 1e-3);
        // Échelle fixe : centré puis décalé, entier.
        z.reset();
        z.scroll = (7.6, 0.0);
        let (x, y, _) = z.layout((1920, 1080), (1000, 500));
        assert_eq!((x, y), (-452.0, -290.0));
    }
}
