//! Vue multiple (`Multiview.cpp`) : aperçu et programme en grand, les
//! scènes en vignettes, dans la disposition choisie dans les paramètres
//! (`MultiviewLayout`). Mêmes mesures qu'OBS : tout est placé dans l'espace
//! de la résolution de base puis ajusté à la fenêtre (`GetScaleAndCenterPos`),
//! bordures de 6 px, scène au programme encadrée de rouge, scène de l'aperçu
//! de vert en mode studio, étiquettes centrées en bas de chaque case.
//!
//! Souris (`OBSProjector`) : un clic sur une scène la met à l'aperçu
//! (`MultiviewMouseSwitch`), un double-clic en mode studio l'envoie au
//! programme (`TransitionOnDoubleClick`).

use crate::App;
use eframe::egui::{self, Color32, FontFamily, FontId, Pos2, Rect, Vec2};
use obs_config::{Config, OpenType};
use std::path::Path;

/// Épaisseur des bordures (`thickness`).
pub const THICKNESS: f32 = 6.0;
/// Couleurs d'OBS (ARGB) : fond des cases, étiquettes, programme, aperçu.
pub const OUTER: Color32 = Color32::from_rgb(0x99, 0x99, 0x99);
pub const BACKGROUND: Color32 = Color32::BLACK;
pub const PROGRAM: Color32 = Color32::from_rgb(0xD0, 0x00, 0x00);
pub const PREVIEW: Color32 = Color32::from_rgb(0x00, 0xD0, 0x00);
/// `labelColor` 0x33000000.
pub const LABEL_BOX: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 0x33);

/// `MultiviewLayout`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    HorizontalTop8,
    HorizontalBottom8,
    VerticalLeft8,
    VerticalRight8,
    HorizontalTop24,
    HorizontalTop18,
    ScenesOnly4,
    ScenesOnly9,
    ScenesOnly16,
    ScenesOnly25,
}

impl Layout {
    /// Valeur de user.ini ; inconnue : la disposition par défaut.
    pub fn from_value(v: i64) -> Self {
        match v {
            1 => Self::HorizontalBottom8,
            2 => Self::VerticalLeft8,
            3 => Self::VerticalRight8,
            4 => Self::HorizontalTop24,
            5 => Self::HorizontalTop18,
            6 => Self::ScenesOnly4,
            7 => Self::ScenesOnly9,
            8 => Self::ScenesOnly16,
            9 => Self::ScenesOnly25,
            _ => Self::HorizontalTop8,
        }
    }
}

/// Réglages de la multivue (`UpdateMultiview`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MvCfg {
    pub layout: Layout,
    /// `MultiviewDrawNames`
    pub names: bool,
    /// `MultiviewDrawAreas`
    pub areas: bool,
    /// `MultiviewMouseSwitch`
    pub mouse: bool,
    /// `TransitionOnDoubleClick`
    pub double_click: bool,
}

impl Default for MvCfg {
    fn default() -> Self {
        Self { layout: Layout::HorizontalTop8, names: true, areas: true, mouse: true, double_click: false }
    }
}

impl MvCfg {
    pub fn read(dir: Option<&Path>) -> Self {
        let d = Self::default();
        let Some(c) = dir.and_then(|d| Config::open(d.join("user.ini"), OpenType::Existing).ok()) else {
            return d;
        };
        let b =
            |k: &str, def: bool| if c.has_user_value("BasicWindow", k) { c.get_bool("BasicWindow", k) } else { def };
        Self {
            layout: Layout::from_value(c.get_int("BasicWindow", "MultiviewLayout")),
            names: b("MultiviewDrawNames", d.names),
            areas: b("MultiviewDrawAreas", d.areas),
            mouse: b("MultiviewMouseSwitch", d.mouse),
            double_click: b("TransitionOnDoubleClick", d.double_click),
        }
    }
}

/// Mesures de `Multiview::Update`, dans l'espace de la résolution de base.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    pub layout: Layout,
    pub fw: f32,
    pub fh: f32,
    /// Case de l'aperçu et du programme (`pvwprgCX`, `pvwprgCY`).
    pub pvwprg: Vec2,
    /// Case d'une scène (`scenesCX`, `scenesCY`).
    pub scene: Vec2,
    /// Nombre de cases de scènes (`maxSrcs`).
    pub max: usize,
    /// Échelle des étiquettes (`ppiScaleY`).
    pub label_scale: f32,
}

pub fn geometry(layout: Layout, fw: f32, fh: f32) -> Geometry {
    use Layout::*;
    let (div, max) = match layout {
        HorizontalTop18 => (2.0, 18),
        HorizontalTop24 => (3.0, 24),
        ScenesOnly4 => (2.0, 4),
        ScenesOnly9 => (3.0, 9),
        ScenesOnly16 => (4.0, 16),
        ScenesOnly25 => (5.0, 25),
        _ => (2.0, 8),
    };
    let pvwprg = Vec2::new(fw / div, fh / div);
    let scene = match layout {
        HorizontalTop18 => pvwprg / 3.0,
        ScenesOnly4 | ScenesOnly9 | ScenesOnly16 | ScenesOnly25 => pvwprg,
        _ => pvwprg / 2.0,
    };
    let label_scale = (pvwprg.y - THICKNESS * 2.0) / fh;
    Geometry { layout, fw, fh, pvwprg, scene, max, label_scale }
}

impl Geometry {
    /// `calcBaseSource` : coin de la case de la scène `i`.
    pub fn scene_pos(&self, i: usize) -> Vec2 {
        use Layout::*;
        let (sx, sy, p) = (self.scene.x, self.scene.y, self.pvwprg);
        let f = i as f32;
        match self.layout {
            HorizontalTop18 | HorizontalTop24 => Vec2::new((i % 6) as f32 * sx, p.y + (i / 6) as f32 * sy),
            VerticalLeft8 => Vec2::new(p.x + if !i.is_multiple_of(2) { sx } else { 0.0 }, (i / 2) as f32 * sy),
            VerticalRight8 => Vec2::new(if !i.is_multiple_of(2) { sx } else { 0.0 }, (i / 2) as f32 * sy),
            HorizontalBottom8 => {
                if i < 4 {
                    Vec2::new(f * sx, 0.0)
                } else {
                    Vec2::new((f - 4.0) * sx, sy)
                }
            }
            ScenesOnly4 => Vec2::new((i % 2) as f32 * sx, (i / 2) as f32 * sy),
            ScenesOnly9 => Vec2::new((i % 3) as f32 * sx, (i / 3) as f32 * sy),
            ScenesOnly16 => Vec2::new((i % 4) as f32 * sx, (i / 4) as f32 * sy),
            ScenesOnly25 => Vec2::new((i % 5) as f32 * sx, (i / 5) as f32 * sy),
            HorizontalTop8 => {
                if i < 4 {
                    Vec2::new(f * sx, p.y)
                } else {
                    Vec2::new((f - 4.0) * sx, p.y + sy)
                }
            }
        }
    }

    /// `calcPreviewProgram` : case de l'aperçu ou du programme (coin de
    /// l'image, bordure comprise, et bas de la case pour l'étiquette).
    /// Rien dans les dispositions « scènes seulement ».
    pub fn pvwprg_pos(&self, program: bool) -> Option<(Vec2, f32)> {
        use Layout::*;
        let (t, p) = (THICKNESS, self.pvwprg);
        let (x, y, label_y) = match self.layout {
            ScenesOnly4 | ScenesOnly9 | ScenesOnly16 | ScenesOnly25 => return None,
            HorizontalTop24 => (t + p.x / 2.0 + if program { p.x } else { 0.0 }, t, p.y),
            VerticalLeft8 => {
                if program {
                    (t, t, p.y)
                } else {
                    (t, p.y + t, p.y * 2.0)
                }
            }
            VerticalRight8 => {
                if program {
                    (p.x + t, t, p.y)
                } else {
                    (p.x + t, p.y + t, p.y * 2.0)
                }
            }
            HorizontalBottom8 => (t + if program { p.x } else { 0.0 }, p.y + t, p.y * 2.0),
            HorizontalTop8 | HorizontalTop18 => (t + if program { p.x } else { 0.0 }, t, p.y),
        };
        Some((Vec2::new(x, y), label_y))
    }

    /// Taille de l'image de l'aperçu et du programme (`ppiCX`, `ppiCY`).
    pub fn ppi(&self) -> Vec2 {
        self.pvwprg - Vec2::splat(THICKNESS * 2.0)
    }

    /// Image d'une scène (`siCX`, `siCY`).
    pub fn si(&self) -> Vec2 {
        self.scene - Vec2::splat(THICKNESS * 2.0)
    }

    /// Scène sous un point de l'espace de base (`GetSourceByPosition`).
    pub fn hit(&self, p: Vec2) -> Option<usize> {
        (0..self.max).find(|&i| {
            let o = self.scene_pos(i);
            p.x >= o.x && p.y >= o.y && p.x < o.x + self.scene.x && p.y < o.y + self.scene.y
        })
    }

    /// Taille de police des étiquettes (`CreateLabel` : `h / 9.81` px, avec
    /// `h` = moitié de la hauteur pour l'aperçu et le programme, tiers pour
    /// les scènes), dans l'espace de base après `ppiScaleY`.
    pub fn label_font(&self, big: bool) -> f32 {
        let h = (self.fh as u32 / if big { 2 } else { 3 }) as f32;
        (h / 9.81).trunc() * self.label_scale
    }
}

/// `GetScaleAndCenterPos` : coin et échelle du dessin dans la fenêtre.
pub fn fit(fw: f32, fh: f32, area: Rect) -> (Pos2, f32) {
    let scale = (area.width() / fw).min(area.height() / fh);
    (area.center() - Vec2::new(fw, fh) * scale / 2.0, scale)
}

/// Scènes affichées : dans l'ordre de la liste, sauf celles qui ont
/// « Afficher dans la multivue » décoché, `maxSrcs` au plus.
pub fn scenes(l: &crate::model::Loaded, max: usize) -> Vec<String> {
    l.order
        .iter()
        .filter(|n| {
            l.scene(n).is_some_and(|(s, _)| {
                let p = &s.private_settings;
                !p.has_user_value("show_in_multiview") || p.get_bool("show_in_multiview")
            })
        })
        .take(max)
        .cloned()
        .collect()
}

/// Espace de la résolution de base placé dans la fenêtre.
#[derive(Clone, Copy)]
struct Space {
    origin: Pos2,
    scale: f32,
}

impl Space {
    fn at(self, v: Vec2) -> Pos2 {
        self.origin + v * self.scale
    }

    fn rect(self, o: Vec2, s: Vec2) -> Rect {
        Rect::from_min_size(self.at(o), s * self.scale)
    }
}

/// Étiquette « nom » centrée en bas d'une case (`labelOffset`).
fn label(painter: &egui::Painter, sp: Space, cell_x: f32, cell_w: f32, bottom: f32, text: &str, size: f32) {
    let font = FontId::new((size * sp.scale).max(1.0), FontFamily::Name("medium".into()));
    let color = Color32::from_rgba_unmultiplied(255, 255, 255, 128);
    let galley = painter.layout_no_wrap(format!(" {text} "), font, color);
    // Taille de l'étiquette dans l'espace de base.
    let (w, h) = (galley.size().x / sp.scale, galley.size().y / sp.scale);
    let t = THICKNESS;
    let x = cell_x + cell_w / 2.0 - w / 2.0;
    let y = bottom - h - t * 3.0;
    painter.rect_filled(
        Rect::from_min_max(sp.at(Vec2::new(x, y)), sp.at(Vec2::new(x + w, y + h + t * 2.0))),
        0.0,
        LABEL_BOX,
    );
    painter.galley(sp.at(Vec2::new(x, y + t)), galley, color);
}

impl App {
    /// Dessin de la vue multiple (`Multiview::Render`).
    pub(crate) fn multiview_ui(&mut self, ui: &mut egui::Ui, area: Rect, key: &str) {
        let Ok(l) = &self.loaded else { return };
        let (fw, fh) = (l.base.width.max(1) as f32, l.base.height.max(1) as f32);
        let cfg = self.mv_cfg;
        let g = geometry(cfg.layout, fw, fh);
        let list = scenes(l, g.max);
        let (origin, scale) = fit(fw, fh, area);
        let sp = Space { origin, scale };
        let rect = move |o: Vec2, s: Vec2| sp.rect(o, s);
        let painter = ui.painter_at(area);
        let t = Vec2::splat(THICKNESS);
        painter.rect_filled(rect(Vec2::ZERO, Vec2::new(fw, fh)), 0.0, OUTER);
        let (program, preview, studio) = (self.program.clone(), self.scene.clone(), self.studio);
        let mut labels = Vec::new();
        for i in 0..g.max {
            let o = g.scene_pos(i);
            let Some(name) = list.get(i) else {
                painter.rect_filled(rect(o + t, g.si()), 0.0, BACKGROUND);
                continue;
            };
            let color = if *name == program {
                PROGRAM
            } else if *name == preview {
                if studio { PREVIEW } else { PROGRAM }
            } else {
                OUTER
            };
            painter.rect_filled(rect(o, g.scene), 0.0, color);
            painter.rect_filled(rect(o + t, g.si()), 0.0, BACKGROUND);
            self.canvas(ui, rect(o + t, g.si()), name, false, &format!("{key}-scene-{i}"), false);
            if cfg.names {
                labels.push((o.x, g.scene.x, o.y + g.scene.y, name.clone(), g.label_font(false)));
            }
        }
        if let Some((pvw, pvw_bottom)) = g.pvwprg_pos(false)
            && let Some((prg, prg_bottom)) = g.pvwprg_pos(true)
        {
            // Hors mode studio, l'aperçu montre la sortie, comme le programme.
            let shown = if studio { preview.clone() } else { program.clone() };
            painter.rect_filled(rect(pvw, g.ppi()), 0.0, BACKGROUND);
            self.canvas(ui, rect(pvw, g.ppi()), &shown, false, &format!("{key}-apercu"), !studio);
            if cfg.areas {
                crate::preview_guides::safe_areas(&painter, rect(pvw, g.ppi()), ui.ctx().pixels_per_point());
            }
            painter.rect_filled(rect(prg, g.ppi()), 0.0, BACKGROUND);
            self.canvas(ui, rect(prg, g.ppi()), &program, false, &format!("{key}-programme"), true);
            if cfg.names {
                let big = g.label_font(true);
                labels.push((pvw.x - THICKNESS, g.pvwprg.x, pvw_bottom, "Aperçu".into(), big));
                labels.push((prg.x - THICKNESS, g.pvwprg.x, prg_bottom, "Programme".into(), big));
            }
            // Place laissée libre par la disposition à 24 scènes.
            if g.layout == Layout::HorizontalTop24 {
                let side = Vec2::new(g.si().x, g.si().y * 2.0 + THICKNESS * 2.0);
                painter.rect_filled(rect(t, side), 0.0, BACKGROUND);
                let x = THICKNESS + 2.5 * (THICKNESS * 2.0 + g.ppi().x);
                painter.rect_filled(rect(Vec2::new(x, THICKNESS), side), 0.0, BACKGROUND);
            }
        }
        for (x, w, bottom, text, size) in labels {
            label(&painter, sp, x, w, bottom, &text, size);
        }
    }

    /// Scène sous le pointeur dans une vue multiple.
    pub(crate) fn multiview_scene_at(&self, area: Rect, pos: Pos2) -> Option<String> {
        let l = self.loaded.as_ref().ok()?;
        let (fw, fh) = (l.base.width.max(1) as f32, l.base.height.max(1) as f32);
        let g = geometry(self.mv_cfg.layout, fw, fh);
        let (origin, scale) = fit(fw, fh, area);
        let i = g.hit((pos - origin) / scale)?;
        scenes(l, g.max).get(i).cloned()
    }

    /// Clic (aperçu) et double-clic (programme, en mode studio) sur une
    /// scène de la vue multiple.
    pub(crate) fn multiview_click(&mut self, area: Rect, pos: Pos2, double: bool) {
        if !self.mv_cfg.mouse {
            return;
        }
        let Some(name) = self.multiview_scene_at(area, pos) else { return };
        if double {
            if self.studio && self.mv_cfg.double_click && self.program != name {
                self.program = name;
                log::info!("User switched Program to scene '{}'", self.program);
                if let Some(d) = self.doc.as_mut() {
                    d.set_current(&self.scene, &self.program);
                }
                self.rebuild_strips();
            }
        } else if self.scene != name {
            self.pick_scene(name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mesures_d_obs() {
        // 1920×1080, disposition par défaut : aperçu et programme en haut,
        // 8 scènes en deux rangées de 4 dessous.
        let g = geometry(Layout::HorizontalTop8, 1920.0, 1080.0);
        assert_eq!((g.pvwprg, g.scene, g.max), (Vec2::new(960.0, 540.0), Vec2::new(480.0, 270.0), 8));
        assert_eq!(g.scene_pos(0), Vec2::new(0.0, 540.0));
        assert_eq!(g.scene_pos(5), Vec2::new(480.0, 810.0));
        assert_eq!(g.pvwprg_pos(false), Some((Vec2::new(6.0, 6.0), 540.0)));
        assert_eq!(g.pvwprg_pos(true), Some((Vec2::new(966.0, 6.0), 540.0)));
        assert_eq!(g.ppi(), Vec2::new(948.0, 528.0));
        assert_eq!(g.si(), Vec2::new(468.0, 258.0));
        assert_eq!(g.hit(Vec2::new(500.0, 820.0)), Some(5));
        assert_eq!(g.hit(Vec2::new(500.0, 100.0)), None);
        // `CreateLabel` : 540 / 9.81 → 55 px, 360 / 9.81 → 36 px.
        assert!((g.label_font(true) - 55.0 * 528.0 / 1080.0).abs() < 1e-4);
        assert!((g.label_font(false) - 36.0 * 528.0 / 1080.0).abs() < 1e-4);

        let g = geometry(Layout::VerticalLeft8, 1920.0, 1080.0);
        assert_eq!(g.scene_pos(3), Vec2::new(1440.0, 270.0));
        assert_eq!(g.pvwprg_pos(false), Some((Vec2::new(6.0, 546.0), 1080.0)));
        let g = geometry(Layout::HorizontalTop24, 1920.0, 1080.0);
        assert_eq!((g.scene, g.max), (Vec2::new(320.0, 180.0), 24));
        assert_eq!(g.scene_pos(7), Vec2::new(320.0, 540.0));
        assert_eq!(g.pvwprg_pos(true).map(|p| p.0), Some(Vec2::new(6.0 + 320.0 + 640.0, 6.0)));
        let g = geometry(Layout::HorizontalTop18, 1920.0, 1080.0);
        assert_eq!(g.scene, Vec2::new(320.0, 180.0));
        assert_eq!(g.scene_pos(17), Vec2::new(5.0 * 320.0, 540.0 + 2.0 * 180.0));
        let g = geometry(Layout::ScenesOnly9, 1920.0, 1080.0);
        assert_eq!((g.scene_pos(4), g.pvwprg_pos(false)), (Vec2::new(640.0, 360.0), None));
        assert_eq!(Layout::from_value(42), Layout::HorizontalTop8);
    }

    #[test]
    fn reglages_de_la_multivue() {
        let d = std::env::temp_dir().join(format!("obs-rs-mv-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(MvCfg::read(Some(&d)), MvCfg::default());
        std::fs::write(
            d.join("user.ini"),
            "[BasicWindow]\nMultiviewLayout=7\nMultiviewDrawNames=false\nTransitionOnDoubleClick=true\n",
        )
        .unwrap();
        let c = MvCfg::read(Some(&d));
        assert_eq!(
            (c.layout, c.names, c.areas, c.mouse, c.double_click),
            (Layout::ScenesOnly9, false, true, true, true)
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn ajustement_centre() {
        let (o, s) = fit(1920.0, 1080.0, Rect::from_min_size(Pos2::ZERO, Vec2::new(960.0, 1000.0)));
        assert_eq!((o, s), (Pos2::new(0.0, 230.0), 0.5));
    }
}
