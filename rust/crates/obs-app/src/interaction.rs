//! Fenêtre « Intéragir avec '…' » (`OBSBasicInteraction`) : la source
//! dessinée ajustée et centrée (`GetScaleAndCenterPos`), souris, molette,
//! clavier et focus envoyés à la source (`obs_source_send_*`). Une seule à
//! la fois (`CreateInteractionWindow`), taille gardée dans
//! `[InteractionWindow]` de global.ini.

use crate::App;
use eframe::egui::{self, Color32, Pos2, Rect};
use obs_config::{Config, OpenType};

/// `OBS_SOURCE_INTERACTION` : seules les sources navigateur l'ont parmi
/// les types portés.
pub(crate) fn interactive(id: &str) -> bool {
    id == "browser_source"
}

/// `INTERACT_*` (`obs-interaction.h`).
mod flag {
    pub const SHIFT: u32 = 1 << 1;
    pub const CONTROL: u32 = 1 << 2;
    pub const ALT: u32 = 1 << 3;
    pub const MOUSE_LEFT: u32 = 1 << 4;
    pub const MOUSE_MIDDLE: u32 = 1 << 5;
    pub const MOUSE_RIGHT: u32 = 1 << 6;
}

/// Délai du double-clic de Windows par défaut (`GetDoubleClickTime`).
const DOUBLE_CLICK: f64 = 0.5;

pub(crate) struct Interaction {
    uuid: String,
    /// Boutons enfoncés dans la vue (Qt garde la souris jusqu'au relâché).
    pressed: [bool; 3],
    last_press: Option<(usize, f64)>,
    focused: Option<bool>,
    /// Taille intérieure à la fermeture (points).
    size: egui::Vec2,
}

fn viewport() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("interaction")
}

/// `TranslateQtKeyboardEventModifiers`
fn key_modifiers(m: egui::Modifiers) -> u32 {
    let mut f = 0;
    if m.shift {
        f |= flag::SHIFT;
    }
    if m.alt {
        f |= flag::ALT;
    }
    if m.ctrl {
        f |= flag::CONTROL;
    }
    f
}

/// `GetSourceRelativeXY` : position dans la source (pixels de la vue),
/// avec le calcul d'OBS (sur l'axe centré seulement, le décalage est
/// retiré) ; faux hors de la source.
pub(crate) fn relative_xy(mouse: (i32, i32), view: (u32, u32), source: (u32, u32)) -> (bool, i32, i32) {
    let (cx, cy) = (source.0.max(1), source.1.max(1));
    let (x, y, scale) = crate::source_select::scale_and_center((cx, cy), view);
    let (rx, ry) = if x > 0 {
        (((mouse.0 - x) as f32 / scale) as i32, (mouse.1 as f32 / scale) as i32)
    } else {
        ((mouse.0 as f32 / scale) as i32, ((mouse.1 - y) as f32 / scale) as i32)
    };
    let inside = (0..=cx as i32).contains(&rx) && (0..=cy as i32).contains(&ry);
    (inside, rx, ry)
}

/// Code de touche virtuelle de Windows (`nativeVirtualKey`).
pub(crate) fn vkey(k: egui::Key) -> u32 {
    use egui::Key as K;
    let name = k.name();
    if name.len() == 1
        && let Some(c) = name.chars().next()
        && (c.is_ascii_uppercase() || c.is_ascii_digit())
    {
        return c as u32;
    }
    match k {
        K::ArrowLeft => 0x25,
        K::ArrowUp => 0x26,
        K::ArrowRight => 0x27,
        K::ArrowDown => 0x28,
        K::Escape => 0x1B,
        K::Tab => 0x09,
        K::Backspace => 0x08,
        K::Enter => 0x0D,
        K::Space => 0x20,
        K::Insert => 0x2D,
        K::Delete => 0x2E,
        K::Home => 0x24,
        K::End => 0x23,
        K::PageUp => 0x21,
        K::PageDown => 0x22,
        K::Comma => 0xBC,
        K::Minus => 0xBD,
        K::Period => 0xBE,
        K::Plus | K::Equals => 0xBB,
        K::Semicolon | K::Colon => 0xBA,
        K::Slash | K::Questionmark => 0xBF,
        K::Backslash | K::Pipe => 0xDC,
        K::OpenBracket | K::OpenCurlyBracket => 0xDB,
        K::CloseBracket | K::CloseCurlyBracket => 0xDD,
        K::Quote => 0xDE,
        K::Backtick => 0xC0,
        K::Exclamationmark => 0xDF,
        _ => {
            // F1 à F35 : 0x70 et suivants.
            name.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()).map_or(0, |n| 0x6F + n)
        }
    }
}

fn button_index(b: egui::PointerButton) -> Option<usize> {
    match b {
        egui::PointerButton::Primary => Some(0),
        egui::PointerButton::Middle => Some(1),
        egui::PointerButton::Secondary => Some(2),
        _ => None,
    }
}

impl App {
    /// `CreateInteractionWindow` : celle d'avant se ferme.
    pub(crate) fn open_interaction(&mut self, uuid: &str) {
        self.close_interaction();
        let (mut cx, mut cy) = (664.0, 562.0);
        if let Some(c) = self.dir.as_ref().and_then(|d| Config::open(d.join("global.ini"), OpenType::Existing).ok()) {
            let (w, h) = (c.get_int("InteractionWindow", "cx"), c.get_int("InteractionWindow", "cy"));
            if w > 400 && h > 400 {
                (cx, cy) = (w as f32, h as f32);
            }
        }
        self.interaction = Some(Interaction {
            uuid: uuid.to_owned(),
            pressed: [false; 3],
            last_press: None,
            focused: None,
            size: egui::vec2(cx, cy),
        });
    }

    /// `closeEvent` : taille enregistrée, focus rendu.
    fn close_interaction(&mut self) {
        let Some(w) = self.interaction.take() else { return };
        if w.focused == Some(true)
            && let Some(v) = &self.video
        {
            v.browser_focus(&w.uuid, false);
        }
        if let Some(d) = &self.dir
            && !self.test
            && let Ok(mut c) = Config::open(d.join("global.ini"), OpenType::Always)
        {
            c.set_int("InteractionWindow", "cx", w.size.x.round() as i64);
            c.set_int("InteractionWindow", "cy", w.size.y.round() as i64);
            if let Err(e) = c.save_safe("tmp", None) {
                log::warn!("global.ini: {e}");
            }
        }
    }

    pub(crate) fn interaction_window(&mut self, ctx: &egui::Context) {
        let Some(uuid) = self.interaction.as_ref().map(|w| w.uuid.clone()) else { return };
        // `SourceRemoved` : la fenêtre se ferme.
        let Some(src) = self.loaded.as_ref().ok().and_then(|l| l.source(&uuid)).cloned() else {
            self.close_interaction();
            return;
        };
        let size = self.interaction.as_ref().map_or(egui::vec2(664.0, 562.0), |w| w.size);
        let b = egui::ViewportBuilder::default()
            .with_title(format!("Intéragir avec '{}'", src.name))
            .with_inner_size(size)
            .with_min_inner_size([200.0, 150.0]);
        let close = ctx.show_viewport_immediate(viewport(), b, |ui, _| {
            let mut close = false;
            egui::CentralPanel::default().frame(egui::Frame::new().inner_margin(9)).show(ui, |ui| {
                let (rect, _) = ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
                self.interaction_view(ui, rect, &src);
            });
            ui.input(|i| {
                if let Some(w) = self.interaction.as_mut()
                    && let Some(r) = i.viewport().inner_rect
                {
                    w.size = r.size();
                }
                close = i.viewport().close_requested();
            });
            close
        });
        if close {
            self.close_interaction();
        }
    }

    /// `DrawPreview` et le filtre d'événements de la vue.
    fn interaction_view(&mut self, ui: &mut egui::Ui, rect: Rect, src: &obs_scene::Source) {
        let ppp = ui.ctx().pixels_per_point();
        let view = ((rect.width() * ppp).round().max(1.0) as u32, (rect.height() * ppp).round().max(1.0) as u32);
        // Fond de l'affichage (`GREY_COLOR_BACKGROUND`).
        ui.painter().rect_filled(rect, 0.0, Color32::from_rgb(0x4C, 0x4C, 0x4C));
        let rendered = match (&self.loaded, self.video.as_mut()) {
            (Ok(l), Some(v)) => v.source(ui.ctx(), l, src),
            _ => None,
        };
        let source_size = rendered.map_or((1, 1), |(_, s)| s);
        if let Some((tex, (cx, cy))) = rendered {
            let (x, y, scale) = crate::source_select::scale_and_center((cx.max(1), cy.max(1)), view);
            let (w, h) = ((scale * cx as f32) as i32, (scale * cy as f32) as i32);
            let r = Rect::from_min_size(
                rect.min + egui::vec2(x as f32 / ppp, y as f32 / ppp),
                egui::vec2(w as f32 / ppp, h as f32 / ppp),
            );
            ui.painter().image(tex, r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        }
        let Some(v) = self.video.as_ref() else { return };
        let Some(w) = self.interaction.as_mut() else { return };
        let uuid = src.uuid.as_str();
        let (events, focused, time, pointer) =
            ui.input(|i| (i.events.clone(), i.viewport().focused, i.time, i.pointer.latest_pos()));
        // `HandleFocusEvent`
        if let Some(f) = focused
            && w.focused != Some(f)
        {
            w.focused = Some(f);
            v.browser_focus(uuid, f);
        }
        let to_px = |p: Pos2| (((p.x - rect.min.x) * ppp).round() as i32, ((p.y - rect.min.y) * ppp).round() as i32);
        let held = |pressed: &[bool; 3]| {
            let mut f = 0;
            for (i, b) in [flag::MOUSE_LEFT, flag::MOUSE_MIDDLE, flag::MOUSE_RIGHT].into_iter().enumerate() {
                if pressed[i] {
                    f |= b;
                }
            }
            f
        };
        let mut i = 0;
        while i < events.len() {
            match &events[i] {
                egui::Event::PointerMoved(p) => {
                    if rect.contains(*p) || w.pressed.iter().any(|b| *b) {
                        // `HandleMouseMoveEvent`
                        let mods = ui.input(|i| key_modifiers(i.modifiers)) | held(&w.pressed);
                        let (inside, x, y) = relative_xy(to_px(*p), view, source_size);
                        v.browser_mouse_move(uuid, x, y, mods, !inside);
                    }
                }
                egui::Event::PointerGone => v.browser_mouse_move(uuid, 0, 0, 0, true),
                egui::Event::PointerButton { pos, button, pressed, modifiers } => {
                    // `HandleMouseClickEvent`
                    if let Some(b) = button_index(*button)
                        && (rect.contains(*pos) || (!pressed && w.pressed[b]))
                    {
                        w.pressed[b] = *pressed;
                        let mut count = 1;
                        if *pressed {
                            if w.last_press.is_some_and(|(lb, t)| lb == b && time - t <= DOUBLE_CLICK) {
                                count = 2;
                                w.last_press = None;
                            } else {
                                w.last_press = Some((b, time));
                            }
                        }
                        let mods = key_modifiers(*modifiers) | held(&w.pressed);
                        let (inside, x, y) = relative_xy(to_px(*pos), view, source_size);
                        if !pressed || inside {
                            v.browser_mouse_click(uuid, x, y, mods, b as i32, !pressed, count);
                        }
                    }
                }
                egui::Event::MouseWheel { unit, delta, modifiers, .. } => {
                    // `HandleMouseWheelEvent` : crans de 120 (`angleDelta`),
                    // ou pixels d'un pavé tactile (`pixelDelta`).
                    if let Some(p) = pointer.filter(|p| rect.contains(*p)) {
                        let d = match unit {
                            egui::MouseWheelUnit::Point => *delta * ppp,
                            egui::MouseWheelUnit::Line => *delta * 120.0,
                            egui::MouseWheelUnit::Page => *delta * 120.0 * 3.0,
                        };
                        let (dx, dy) = if d.x != 0.0 { (d.x as i32, 0) } else { (0, d.y as i32) };
                        let (inside, x, y) = relative_xy(to_px(p), view, source_size);
                        if inside {
                            v.browser_mouse_wheel(uuid, x, y, key_modifiers(*modifiers), dx, dy);
                        }
                    }
                }
                egui::Event::Key { key, pressed, modifiers, .. } if focused != Some(false) => {
                    // `HandleKeyEvent` : le texte tapé suit la touche.
                    let mut text = String::new();
                    if *pressed && let Some(egui::Event::Text(t)) = events.get(i + 1) {
                        text = t.clone();
                        i += 1;
                    }
                    v.browser_key(uuid, vkey(*key), key_modifiers(*modifiers), &text, !pressed);
                }
                egui::Event::Text(t) if focused != Some(false) => {
                    // Caractère sans touche (touche morte, AltGr).
                    let mods = ui.input(|i| key_modifiers(i.modifiers));
                    v.browser_key(uuid, 0, mods, t, false);
                    v.browser_key(uuid, 0, mods, t, true);
                }
                _ => {}
            }
            i += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn position_dans_la_source() {
        // Source 800 × 600 dans une vue 1000 × 600 : bandes à gauche et à
        // droite (x = 100), échelle 1.
        assert_eq!(relative_xy((100, 0), (1000, 600), (800, 600)), (true, 0, 0));
        assert_eq!(relative_xy((500, 300), (1000, 600), (800, 600)), (true, 400, 300));
        assert_eq!(relative_xy((50, 300), (1000, 600), (800, 600)), (false, -50, 300));
        // Vue haute : bandes en haut et en bas, échelle 0,5.
        assert_eq!(relative_xy((200, 150), (400, 600), (800, 600)), (true, 400, 0));
        assert_eq!(relative_xy((200, 50), (400, 600), (800, 600)), (false, 400, -200));
    }

    #[test]
    fn touches_virtuelles() {
        assert_eq!(vkey(egui::Key::A), 0x41);
        assert_eq!(vkey(egui::Key::Num7), 0x37);
        assert_eq!(vkey(egui::Key::F1), 0x70);
        assert_eq!(vkey(egui::Key::F12), 0x7B);
        assert_eq!(vkey(egui::Key::Enter), 0x0D);
        assert_eq!(vkey(egui::Key::ArrowDown), 0x28);
    }
}
