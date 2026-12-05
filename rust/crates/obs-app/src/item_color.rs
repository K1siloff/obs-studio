//! « Définir la couleur » d'un élément de la liste des sources, comme OBS
//! (`AddBackgroundColorMenu`, `ColorChange`, `SourceTreeItem`) : effacer,
//! couleur personnalisée ou l'une des huit pastilles. Rangée dans les
//! `private_settings` de l'élément : `color-preset` (0 aucune, 1
//! personnalisée, 2 à 9 les pastilles) et `color` (`#aarrggbb`, la forme
//! `HexArgb` de Qt).

use crate::App;
use crate::edit::Cmd;
use crate::theme::*;
use eframe::egui::{self, Align, Color32, Key, Layout, Pos2, Rect, RichText, Sense, Stroke, ecolor::Hsva};
use obs_scene::SceneItem;
use std::time::Instant;

/// Les pastilles de `SourceTree` (`bgColor` 1 à 8), à 33 % d'opacité.
const PRESETS: [([u8; 3], &str); 8] = [
    ([255, 68, 68], "Rouge"),
    ([255, 255, 68], "Jaune"),
    ([68, 255, 68], "Vert"),
    ([68, 255, 255], "Cyan"),
    ([68, 68, 255], "Bleu"),
    ([255, 68, 255], "Magenta"),
    ([68, 68, 68], "Gris"),
    ([255, 255, 255], "Blanc"),
];
/// « 33% » lu par Qt : arrondi de 0,33 × 255.
const PRESET_ALPHA: u8 = 84;
/// Couleur proposée quand l'élément n'en a pas encore (`#55FF0000`).
const DEFAULT_CUSTOM: [u8; 4] = [255, 0, 0, 0x55];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ItemColor {
    None,
    /// RVBA non prémultiplié ; `None` : texte illisible, rien n'est peint
    /// (la feuille de style de Qt l'ignore aussi).
    Custom(Option<[u8; 4]>),
    /// Pastille, à partir de 1.
    Preset(u8),
}

/// `#RGB`, `#RRGGBB` ou `#AARRGGBB`, comme `QColor`.
pub(crate) fn parse_hex(s: &str) -> Option<[u8; 4]> {
    let h = s.trim().strip_prefix('#')?;
    if !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    match h.len() {
        3 => {
            let d = |i: usize| u8::from_str_radix(&h[i..i + 1], 16).ok().map(|v| v * 17);
            Some([d(0)?, d(1)?, d(2)?, 255])
        }
        6 => Some([byte(0)?, byte(2)?, byte(4)?, 255]),
        8 => Some([byte(2)?, byte(4)?, byte(6)?, byte(0)?]),
        _ => None,
    }
}

/// `QColor::name(QColor::HexArgb)` : `#aarrggbb` en minuscules.
pub(crate) fn to_hex([r, g, b, a]: [u8; 4]) -> String {
    format!("#{a:02x}{r:02x}{g:02x}{b:02x}")
}

fn preset_color(i: u8) -> Option<Color32> {
    let ([r, g, b], _) = PRESETS.get(usize::from(i).checked_sub(1)?)?;
    Some(Color32::from_rgba_unmultiplied(*r, *g, *b, PRESET_ALPHA))
}

impl ItemColor {
    pub fn of(item: &SceneItem) -> Self {
        let p = &item.private_settings;
        match p.get_int("color-preset") {
            1 => Self::Custom(parse_hex(p.get_string("color"))),
            n if n > 1 => Self::Preset((n - 1).min(255) as u8),
            _ => Self::None,
        }
    }

    /// Ce que `ColorChange` écrit.
    pub fn save_into(self, item: &mut SceneItem) {
        let p = &mut item.private_settings;
        let (preset, color) = match self {
            Self::None => (0, String::new()),
            Self::Custom(c) => (1, c.map(to_hex).unwrap_or_default()),
            Self::Preset(i) => (i64::from(i) + 1, String::new()),
        };
        p.set_int("color-preset", preset);
        p.set_string("color", &color);
    }

    /// Fond de la ligne.
    pub fn fill(self) -> Option<Color32> {
        match self {
            Self::None => None,
            Self::Custom(c) => c.map(|[r, g, b, a]| Color32::from_rgba_unmultiplied(r, g, b, a)),
            Self::Preset(i) => preset_color(i),
        }
    }
}

/// Une pastille de 22 px, cerclée plus fort quand elle est choisie.
fn swatch(ui: &mut egui::Ui, i: u8, chosen: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), Sense::click());
    let name = PRESETS[usize::from(i) - 1].1;
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, chosen, name));
    let p = ui.painter();
    p.rect_filled(rect, 3.0, BACKGROUND());
    if let Some(c) = preset_color(i) {
        p.rect_filled(rect, 3.0, c);
    }
    let h = fade(ui.ctx(), resp.id.with("survol"), resp.hovered(), HOVER_TIME);
    let stroke = if chosen { Stroke::new(2.0, TITLE()) } else { Stroke::new(1.0, mix(BORDER(), BUTTON(), h)) };
    p.rect_stroke(rect, 3.0, stroke, egui::StrokeKind::Inside);
    resp.on_hover_text(name)
}

/// Le sous-menu « Définir la couleur ».
pub(crate) fn color_menu(ui: &mut egui::Ui, scene: &str, id: i64, current: ItemColor, cmd: &mut Option<Cmd>) {
    ui.set_min_width(150.0);
    let set = |color| Cmd::ItemColor { scene: scene.to_owned(), id, color };
    if ui.radio(current == ItemColor::None, "Effacer").clicked() {
        *cmd = Some(set(ItemColor::None));
        ui.close();
    }
    if ui.radio(matches!(current, ItemColor::Custom(_)), "Couleur personnalisée").clicked() {
        *cmd = Some(Cmd::CustomColor { scene: scene.to_owned(), id });
        ui.close();
    }
    ui.separator();
    for row in 0..2u8 {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for col in 1..=4u8 {
                let i = row * 4 + col;
                if swatch(ui, i, current == ItemColor::Preset(i)).clicked() {
                    *cmd = Some(set(ItemColor::Preset(i)));
                    ui.close();
                }
            }
        });
    }
}

/// Boîte de choix de couleur (`QColorDialog`) : carré, teinte, opacité si
/// `alpha`, code HTML, OK / Annuler. Sert à la couleur des éléments et à
/// la page Accessibilité.
#[derive(Clone, Debug)]
pub(crate) struct Pick {
    pub title: String,
    pub alpha: bool,
    /// État du sélecteur (garde la teinte d'un gris).
    hsva: Hsva,
    /// La couleur retenue, exacte (un code tapé n'est pas arrondi).
    rgba: [u8; 4],
    hex: String,
    at: Instant,
}

impl Pick {
    pub fn new(title: impl Into<String>, rgba: [u8; 4], alpha: bool) -> Self {
        let rgba = if alpha { rgba } else { [rgba[0], rgba[1], rgba[2], 255] };
        Self {
            title: title.into(),
            alpha,
            hsva: Hsva::from_srgba_unmultiplied(rgba),
            rgba,
            hex: if alpha { to_hex(rgba) } else { to_hex_rgb(rgba) },
            at: Instant::now(),
        }
    }

    pub fn rgba(&self) -> [u8; 4] {
        self.rgba
    }

    /// Dessine la boîte ; `Some(true)` : OK, `Some(false)` : Annuler.
    pub fn modal(&mut self, ctx: &egui::Context, id: &str) -> Option<bool> {
        let mut answer = None;
        let t = appear(self.at.elapsed().as_secs_f32());
        egui::Modal::new(egui::Id::unique(id)).show(ctx, |ui| {
            ui.multiply_opacity(t);
            ui.set_width(260.0);
            ui.add_space(6.0 * (1.0 - t));
            ui.label(RichText::new(&self.title).font(medium(15.0)).color(TITLE()));
            ui.add_space(8.0);
            if picker(ui, &mut self.hsva, self.alpha) {
                self.rgba = self.hsva.to_srgba_unmultiplied();
                if !self.alpha {
                    self.rgba[3] = 255;
                }
                self.hex = if self.alpha { to_hex(self.rgba) } else { to_hex_rgb(self.rgba) };
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                // La couleur obtenue, sur un damier si elle est transparente.
                let (r, _) = ui.allocate_exact_size(egui::vec2(36.0, 22.0), Sense::hover());
                checkers(ui.painter(), r);
                let [cr, cg, cb, ca] = self.rgba;
                ui.painter().rect_filled(r, 0.0, Color32::from_rgba_unmultiplied(cr, cg, cb, ca));
                ui.painter().rect_stroke(r, 2.0, Stroke::new(1.0, BORDER()), egui::StrokeKind::Outside);
                ui.add_space(8.0);
                ui.label("HTML");
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.hex).desired_width(110.0).font(egui::TextStyle::Monospace),
                );
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Code de la couleur"));
                if r.changed()
                    && let Some(mut c) = parse_hex(&self.hex)
                {
                    if !self.alpha {
                        c[3] = 255;
                    }
                    self.hsva = Hsva::from_srgba_unmultiplied(c);
                    self.rgba = c;
                }
            });
            ui.add_space(12.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let ok = egui::Button::new(RichText::new("OK").color(TITLE())).fill(PRIMARY());
                if ui.add(ok).clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                    answer = Some(true);
                }
                if ui.button("Annuler").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                    answer = Some(false);
                }
            });
        });
        answer
    }
}

/// `#RRGGBB` (`HexRgb`).
pub(crate) fn to_hex_rgb([r, g, b, _]: [u8; 4]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// Fenêtre « Couleur personnalisée » (`QColorDialog` avec alpha) : la
/// ligne suit la couleur en direct, Annuler la rend.
pub(crate) struct ColorDialog {
    pub scene: String,
    pub id: i64,
    pick: Pick,
}

impl ColorDialog {
    pub fn rgba(&self) -> [u8; 4] {
        self.pick.rgba()
    }
}

/// Damier sous les couleurs transparentes.
fn checkers(p: &egui::Painter, rect: Rect) {
    p.rect_filled(rect, 0.0, Color32::from_gray(58));
    let n = 7.0;
    let (cols, rows) = ((rect.width() / n).ceil() as i32, (rect.height() / n).ceil() as i32);
    for y in 0..rows {
        for x in (y % 2..cols).step_by(2) {
            let min = rect.min + egui::vec2(x as f32 * n, y as f32 * n);
            let r = Rect::from_min_size(min, egui::vec2(n, n)).intersect(rect);
            p.rect_filled(r, 0.0, Color32::from_gray(96));
        }
    }
}

/// Maillage en dégradé : `at(x, y)` donne la couleur, x et y de 0 à 1.
fn gradient(p: &egui::Painter, rect: Rect, nx: usize, ny: usize, at: impl Fn(f32, f32) -> Color32) {
    let mut mesh = egui::Mesh::default();
    for j in 0..=ny {
        for i in 0..=nx {
            let (x, y) = (i as f32 / nx as f32, j as f32 / ny as f32);
            let pos = Pos2::new(rect.left() + x * rect.width(), rect.top() + y * rect.height());
            mesh.colored_vertex(pos, at(x, y));
        }
    }
    let w = (nx + 1) as u32;
    for j in 0..ny as u32 {
        for i in 0..nx as u32 {
            let a = j * w + i;
            mesh.add_triangle(a, a + 1, a + w);
            mesh.add_triangle(a + 1, a + w + 1, a + w);
        }
    }
    p.add(egui::Shape::mesh(mesh));
}

fn opaque(h: f32, s: f32, v: f32) -> Color32 {
    Hsva::new(h, s, v, 1.0).into()
}

/// Carré saturation (x) et luminosité (y), comme celui de `QColorDialog`.
fn sv_square(ui: &mut egui::Ui, hsva: &mut Hsva) -> bool {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(260.0, 160.0), Sense::click_and_drag());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, "Saturation et luminosité"));
    let mut changed = false;
    if let Some(pos) = resp.interact_pointer_pos() {
        hsva.s = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
        hsva.v = 1.0 - ((pos.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
        changed = true;
    }
    let h = hsva.h;
    gradient(ui.painter(), rect, 16, 16, |x, y| opaque(h, x, 1.0 - y));
    ui.painter().rect_stroke(rect, 2.0, Stroke::new(1.0, BORDER()), egui::StrokeKind::Outside);
    let mark = Pos2::new(rect.left() + hsva.s * rect.width(), rect.top() + (1.0 - hsva.v) * rect.height());
    ui.painter().circle_stroke(mark, 5.0, Stroke::new(2.0, Color32::WHITE));
    ui.painter().circle_stroke(mark, 6.5, Stroke::new(1.0, Color32::BLACK));
    changed
}

/// Barre horizontale (teinte ou opacité), valeur de 0 à 1.
fn bar(ui: &mut egui::Ui, name: &str, value: &mut f32, alpha: bool, at: impl Fn(f32) -> Color32) -> bool {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(260.0, 14.0), Sense::click_and_drag());
    let v = *value;
    resp.widget_info(|| egui::WidgetInfo::slider(true, f64::from(v), name));
    let mut changed = false;
    if let Some(pos) = resp.interact_pointer_pos() {
        *value = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
        changed = true;
    }
    let p = ui.painter();
    if alpha {
        checkers(p, rect);
    }
    gradient(p, rect, 48, 1, |x, _| at(x));
    p.rect_stroke(rect, 2.0, Stroke::new(1.0, BORDER()), egui::StrokeKind::Outside);
    let x = rect.left() + *value * rect.width();
    let knob = Rect::from_center_size(Pos2::new(x, rect.center().y), egui::vec2(6.0, rect.height() + 6.0));
    p.rect(knob, 2.0, Color32::WHITE, Stroke::new(1.0, Color32::BLACK), egui::StrokeKind::Outside);
    changed
}

/// Le sélecteur : carré, teinte, opacité ; vrai si la couleur a bougé.
fn picker(ui: &mut egui::Ui, hsva: &mut Hsva, alpha: bool) -> bool {
    ui.spacing_mut().item_spacing.y = 10.0;
    let mut changed = sv_square(ui, hsva);
    let (s, v) = (hsva.s.max(0.0), hsva.v.max(0.0));
    changed |= bar(ui, "Teinte", &mut hsva.h, false, |x| opaque(x, 1.0, 1.0));
    if !alpha {
        return changed;
    }
    let h = hsva.h;
    changed |= bar(ui, "Opacité", &mut hsva.a, true, |x| {
        let [r, g, b, _] = Hsva::new(h, s, v, 1.0).to_srgba_unmultiplied();
        Color32::from_rgba_unmultiplied(r, g, b, (x * 255.0).round() as u8)
    });
    changed
}

impl App {
    /// Ouvre la fenêtre de couleur sur la couleur rangée, sinon `#55FF0000`.
    pub(crate) fn open_color_dialog(&mut self, scene: String, id: i64) {
        let Some((item, _)) = self.item_at(&scene, id) else { return };
        let rgba = parse_hex(item.private_settings.get_string("color")).unwrap_or(DEFAULT_CUSTOM);
        self.color_dialog = Some(ColorDialog { scene, id, pick: Pick::new("Couleur personnalisée", rgba, true) });
    }

    pub(crate) fn color_modal(&mut self, ctx: &egui::Context) {
        let Some(d) = self.color_dialog.as_mut() else { return };
        let Some(ok) = d.pick.modal(ctx, "couleur-element") else { return };
        let Some(d) = self.color_dialog.take() else { return };
        if ok {
            let color = ItemColor::Custom(Some(d.rgba()));
            self.run(Cmd::ItemColor { scene: d.scene, id: d.id, color });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use obs_data::Data;

    #[test]
    fn lu_et_ecrit_comme_obs() {
        assert_eq!(parse_hex("#55FF0000"), Some([255, 0, 0, 0x55]));
        assert_eq!(parse_hex("#00ff80"), Some([0, 255, 128, 255]));
        assert_eq!(parse_hex("#f0a"), Some([255, 0, 170, 255]));
        assert_eq!(parse_hex("rouge"), None);
        assert_eq!(to_hex([255, 0, 0, 0x55]), "#55ff0000");

        let kind = obs_scene::item::ItemKind { is_group: false, is_scene: false, in_group: false };
        let canvas = obs_scene::Canvas { width: 1920, height: 1080 };
        let mut item = SceneItem::from_data(&Data::new(), canvas, kind);
        assert_eq!(ItemColor::of(&item), ItemColor::None);
        ItemColor::Preset(3).save_into(&mut item);
        assert_eq!(item.private_settings.get_int("color-preset"), 4);
        assert_eq!(ItemColor::of(&item), ItemColor::Preset(3));
        assert_eq!(ItemColor::of(&item).fill(), Some(Color32::from_rgba_unmultiplied(68, 255, 68, 84)));
        ItemColor::Custom(Some([1, 2, 3, 4])).save_into(&mut item);
        assert_eq!(item.private_settings.get_string("color"), "#04010203");
        assert_eq!(ItemColor::of(&item), ItemColor::Custom(Some([1, 2, 3, 4])));
        ItemColor::None.save_into(&mut item);
        assert_eq!(item.private_settings.get_int("color-preset"), 0);
        assert_eq!(item.private_settings.get_string("color"), "");
        // Pastille inconnue (au-delà de 9) : rien n'est peint.
        item.private_settings.set_int("color-preset", 12);
        assert_eq!(ItemColor::of(&item).fill(), None);
    }
}
