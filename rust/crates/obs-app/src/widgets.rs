//! Éléments d'interface : lignes de liste, en-têtes de blocs, boutons-icônes,
//! vumètres et curseurs de volume.
//!
//! Le vumètre mélange les deux références : la disposition et les repères
//! d'OBS (`VolumeMeter::paintEvent` : graduations tous les 6 dB, crête
//! maintenue, repère de la moyenne, témoin d'entrée, écrêtage d'une seconde,
//! couleurs grises en sourdine) avec les barres fines et les couleurs d'un
//! éditeur de diffusion moderne.

use crate::audio::{Display, ERROR_LEVEL, MINIMUM_INPUT_LEVEL, MINIMUM_LEVEL, WARNING_LEVEL};
use crate::theme::*;
use eframe::egui::{self, Align, Align2, Color32, FontId, Layout, Pos2, Rect, RichText, Sense, Stroke, Vec2};

/// Repère à gauche d'une ligne survolée ou choisie.
fn edge_bar(p: &egui::Painter, rect: Rect, t: f32) {
    let h = (rect.height() - 8.0) * t;
    let bar = Rect::from_center_size(Pos2::new(rect.left() + 2.5, rect.center().y), egui::vec2(3.0, h));
    p.rect_filled(bar, 1.5, ACCENT().gamma_multiply(t));
}

/// Ce que dit la couleur d'un bouton du bloc Commandes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Au repos.
    Idle,
    /// L'action principale du bloc.
    Go,
    /// Coché : en marche.
    On,
    /// En direct ou en train d'enregistrer.
    Live,
}

/// Bouton du bloc Commandes : icône, texte et couleur de son état.
pub fn command(ui: &egui::Ui, label: &str, glyph: &str, tone: Tone) -> egui::Button<'static> {
    let (fill, edge, ink) = match tone {
        Tone::Idle => (BUTTON_BG(), mix(BUTTON_BG(), BUTTON_BORDER_HOVER(), 0.35), TITLE()),
        Tone::Go | Tone::On => (PRIMARY(), ACCENT(), ON_PRIMARY()),
        Tone::Live => (mix(WARNING(), Color32::BLACK, 0.2), WARNING(), Color32::WHITE),
    };
    // Bloc étroit : le texte avant l'icône.
    let label = crate::langue::tr(label);
    let room = ui.available_width() > 190.0;
    let text = if room { format!("{glyph}  {label}") } else { label.to_string() };
    // Le point rouge d'un enregistrement prêt à partir.
    let mut job = egui::text::LayoutJob::default();
    let font = egui::TextStyle::Button.resolve(ui.style());
    for (i, part) in [&text[..text.len() - label.len()], &*label].into_iter().enumerate() {
        let red = i == 0 && tone == Tone::Idle && glyph == egui_phosphor::regular::RECORD;
        let c = if red { WARNING() } else { ink };
        job.append(part, 0.0, egui::TextFormat::simple(font.clone(), c));
    }
    egui::Button::new(job).fill(fill).stroke(Stroke::new(1.0, edge)).wrap_mode(egui::TextWrapMode::Truncate)
}

/// Nom d'un bouton dont le texte porte une icône (lecteurs d'écran).
pub fn named(resp: egui::Response, label: &str) -> egui::Response {
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, resp.enabled(), label));
    resp
}

/// Une ligne de liste : icône, texte, indicateurs à droite. `caret` :
/// `Some(ouvert)` pour un groupe qu'on peut replier. Renvoie la réponse,
/// vrai si le triangle du groupe a été cliqué, et l'indicateur de droite
/// cliqué (son rang dans `right`).
#[allow(clippy::too_many_arguments)]
pub fn row_ex(
    ui: &mut egui::Ui,
    selected: bool,
    indent: f32,
    caret: Option<bool>,
    glyph: &str,
    text: &str,
    right: &[(&str, Color32, &str)],
    dim: bool,
) -> (egui::Response, bool, Option<usize>) {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), Sense::click_and_drag());
    let p = ui.painter();
    // Sélection et survol des listes d'OBS, en fondu : le survol apparaît
    // vite, la sélection se pose un peu plus lentement.
    let ctx = ui.ctx();
    let h = fade(ctx, resp.id.with("survol"), resp.hovered(), HOVER_TIME);
    let s = fade(ctx, resp.id.with("choix"), selected, SELECT_TIME);
    if crate::list_motion::gliding(ctx) {
        // Liste animée : la sélection est un surlignage qui glisse, peint
        // par la liste ; la ligne ne montre que son survol.
        if h > 0.0 && !selected {
            p.rect(
                rect,
                2.0,
                HOVER_BG().gamma_multiply(h),
                Stroke::new(1.0, HOVER_EDGE().gamma_multiply(h)),
                egui::StrokeKind::Inside,
            );
            edge_bar(p, rect, h);
        }
    } else if h > 0.0 || s > 0.0 {
        let fill = mix(HOVER_BG().gamma_multiply(h), PRIMARY(), s);
        let stroke = mix(HOVER_EDGE().gamma_multiply(h), ACCENT(), s);
        p.rect(rect, 2.0, fill, Stroke::new(1.0, stroke), egui::StrokeKind::Inside);
        edge_bar(p, rect, h.max(s));
    }
    // Nom lu par les lecteurs d'écran (et retrouvé par les tests).
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, selected, text));
    let base = if dim { ICON() } else { PARAGRAPH() };
    let text_color = mix(base, TITLE(), s.max(h));
    let mut left = rect.left() + 12.0 + indent;
    let mut caret_clicked = false;
    if let Some(open) = caret {
        let r = Rect::from_center_size(Pos2::new(left + 6.0, rect.center().y), egui::vec2(16.0, 24.0));
        let g = if open { egui_phosphor::regular::CARET_DOWN } else { egui_phosphor::regular::CARET_RIGHT };
        let hovered = ui.rect_contains_pointer(r);
        p.text(
            r.center(),
            Align2::CENTER_CENTER,
            g,
            FontId::proportional(12.0),
            if hovered { TITLE() } else { ICON() },
        );
        caret_clicked = resp.clicked() && resp.interact_pointer_pos().is_some_and(|pos| r.contains(pos));
        left += 18.0;
    }
    // Sans icône (« Icônes de source » décoché) : le nom prend sa place.
    if !glyph.is_empty() {
        p.text(
            Pos2::new(left, rect.center().y),
            Align2::LEFT_CENTER,
            glyph,
            FontId::proportional(15.0),
            mix(mix(PARAGRAPH(), ACCENT_LIGHT(), h), TITLE(), s),
        );
    }
    let mut x = rect.right() - 10.0;
    let mut hover_tip = None;
    let mut right_clicked = None;
    for (k, (g, c, tip)) in right.iter().enumerate().rev() {
        let r = Rect::from_center_size(Pos2::new(x - 7.0, rect.center().y), egui::vec2(20.0, 20.0));
        let hovered = ui.rect_contains_pointer(r);
        let t = fade(ui.ctx(), resp.id.with(("indicateur", k)), hovered, HOVER_TIME);
        if t > 0.0 {
            p.rect_filled(r, 4.0, ACCENT().gamma_multiply(0.45 * t));
        }
        p.text(r.center(), Align2::CENTER_CENTER, *g, FontId::proportional(14.0), mix(*c, TITLE(), t));
        if hovered && !tip.is_empty() {
            hover_tip = Some(*tip);
        }
        if resp.clicked() && resp.interact_pointer_pos().is_some_and(|pos| r.contains(pos)) {
            right_clicked = Some(k);
        }
        x -= 22.0;
    }
    // Le nom d'une scène ou d'une source, jamais traduit.
    let galley = egui::translate::untranslated(|| p.layout_no_wrap(text.to_owned(), text_font(13.0), text_color));
    let start = if glyph.is_empty() { left } else { left + 24.0 };
    let clip = Rect::from_min_max(Pos2::new(start, rect.top()), Pos2::new(x - 4.0, rect.bottom()));
    p.with_clip_rect(clip).galley(Pos2::new(start, rect.center().y - galley.size().y / 2.0), galley, text_color);
    let resp = match hover_tip {
        Some(t) => resp.on_hover_text(t),
        None => resp,
    };
    (resp, caret_clicked, right_clicked)
}

pub fn row(
    ui: &mut egui::Ui,
    selected: bool,
    indent: f32,
    glyph: &str,
    text: &str,
    right: &[(&str, Color32, &str)],
    dim: bool,
) -> egui::Response {
    row_ex(ui, selected, indent, None, glyph, text, right, dim).0
}

/// Case d'une scène en mode grille (`SceneTree` en `IconMode`) : nom
/// centré, sélection et survol en fondu comme les lignes, pastille de la
/// scène au programme.
pub fn tile(ui: &mut egui::Ui, size: Vec2, selected: bool, text: &str, live: bool, dim: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let rect = rect.shrink(2.0);
    let p = ui.painter();
    let ctx = ui.ctx();
    let h = fade(ctx, resp.id.with("survol"), resp.hovered(), HOVER_TIME);
    let s = fade(ctx, resp.id.with("choix"), selected, SELECT_TIME);
    let fill = mix(mix(BACKGROUND(), HOVER_BG(), h), PRIMARY(), s);
    let stroke = mix(mix(BORDER(), ACCENT(), h), ACCENT(), s);
    p.rect(rect, 3.0, fill, Stroke::new(1.0, stroke), egui::StrokeKind::Inside);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, selected, text));
    let base = if dim { ICON() } else { PARAGRAPH() };
    let color = mix(base, TITLE(), s.max(h));
    let mut right = rect.right() - 6.0;
    if live {
        let c = Pos2::new(rect.right() - 10.0, rect.center().y);
        p.circle_filled(c, 3.5, WARNING());
        right -= 12.0;
    }
    let galley = egui::translate::untranslated(|| p.layout_no_wrap(text.to_owned(), text_font(13.0), color));
    let w = galley.size().x;
    let clip = Rect::from_min_max(Pos2::new(rect.left() + 6.0, rect.top()), Pos2::new(right, rect.bottom()));
    let x = (rect.center().x - w / 2.0).max(clip.left());
    p.with_clip_rect(clip).galley(Pos2::new(x, rect.center().y - galley.size().y / 2.0), galley, color);
    if live { resp.on_hover_text("Scène au programme") } else { resp }
}

/// En-tête d'un bloc : titre de 16 px, contenu à droite.
pub fn header(ui: &mut egui::Ui, title: &str, right: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.set_height(32.0);
        ui.label(RichText::new(title).font(medium(16.0)).color(TITLE()));
        ui.with_layout(Layout::right_to_left(Align::Center), right);
    });
    ui.add_space(4.0);
}

/// Le cadre sombre d'un bloc, sur toute la hauteur restante, avec un
/// défilement vertical (ou horizontal).
pub fn section_box<R>(ui: &mut egui::Ui, id: &str, horizontal: bool, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let rect = ui.available_rect_before_wrap();
    ui.painter().rect_filled(rect, 4.0, SECTION());
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(rect.shrink2(egui::vec2(4.0, 4.0))));
    let area = if horizontal { egui::ScrollArea::horizontal() } else { egui::ScrollArea::vertical() };
    let r = area.id_salt(id).auto_shrink(false).show(&mut child, add).inner;
    ui.allocate_rect(rect, Sense::hover());
    r
}

/// Bouton-icône carré, comme ceux des en-têtes et du mixeur.
pub fn icon_button(ui: &mut egui::Ui, glyph: &str, color: Color32, tip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(28.0, 28.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), tip));
    let t = fade(ui.ctx(), resp.id.with("survol"), resp.hovered() && ui.is_enabled(), HOVER_TIME);
    let pressed = fade(ui.ctx(), resp.id.with("appui"), resp.is_pointer_button_down_on(), 0.06);
    if t > 0.0 {
        let fill = mix(HOVER_BG(), PRIMARY(), pressed).gamma_multiply(t);
        let edge = Stroke::new(1.0, HOVER_EDGE().gamma_multiply(t));
        ui.painter().rect(rect.shrink(pressed), 5.0, fill, edge, egui::StrokeKind::Inside);
    }
    let c = if ui.is_enabled() { mix(color, TITLE(), t) } else { color.gamma_multiply(0.4) };
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, glyph, FontId::proportional(17.0 - pressed), c);
    resp.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn db_text(db: f32) -> String {
    if db == f32::NEG_INFINITY { "-∞ dB".into() } else { format!("{db:.1} dB").replace('.', ",") }
}

// ------------------------------------------------------------------ vumètre

/// Épaisseur d'un canal, écart entre deux canaux, témoin d'entrée.
const THICKNESS: f32 = 3.0;
const GAP: f32 = 2.0;
const INDICATOR: f32 = 3.0;
/// Place prise par les graduations (sous le vumètre, ou à sa droite).
pub const TICKS_H: f32 = 14.0;
pub const TICKS_V: f32 = 24.0;

/// Largeur (ou hauteur) occupée par `n` canaux.
pub fn meter_extent(n: usize) -> f32 {
    n.max(1) as f32 * (THICKNESS + GAP) - GAP
}

struct MeterColors {
    fg: [Color32; 3],
    bg: [Color32; 3],
    magnitude: Color32,
    clip: Color32,
}

/// Couleurs du vumètre d'OBS (Yami) ; en sourdine, ses couleurs
/// « désactivées ».
fn meter_colors(muted: bool) -> MeterColors {
    let rgb = Color32::from_rgb;
    if muted {
        MeterColors {
            fg: [rgb(0xd2, 0xd2, 0xd2), rgb(0xd2, 0xd2, 0xd2), rgb(0xb4, 0xb4, 0xb4)],
            bg: [rgb(0x64, 0x64, 0x64), rgb(0x82, 0x82, 0x82), rgb(0x41, 0x41, 0x41)],
            magnitude: Color32::BLACK,
            clip: Color32::WHITE,
        }
    } else {
        // Couleurs de Yami, ou celles de Paramètres > Accessibilité.
        let a = crate::a11y::colors();
        MeterColors { fg: a.meter_fg, bg: a.meter_bg, magnitude: Color32::BLACK, clip: Color32::WHITE }
    }
}

/// Position d'un niveau sur une échelle de `len` pixels (-60 dB à 0),
/// arrondie vers zéro comme `VolumeMeter::convertToInt`.
fn level_pos(len: f32, db: f32) -> f32 {
    if db.is_nan() || db == f32::NEG_INFINITY {
        return f32::NEG_INFINITY;
    }
    (len - (db * len / MINIMUM_LEVEL).trunc()).min(len)
}

/// Dessine un vumètre de `n` canaux dans `rect` (graduations comprises si
/// `ticks`) : horizontal de gauche à droite, ou vertical de bas en haut.
pub fn meter(p: &egui::Painter, rect: Rect, d: &Display, n: usize, muted: bool, vertical: bool, ticks: bool) {
    let n = n.max(1);
    let c = meter_colors(muted);
    let extent = meter_extent(n);
    let len = if vertical { rect.height() - INDICATOR - 2.0 } else { rect.width() - INDICATOR - 2.0 }.floor();
    if len <= 4.0 {
        return;
    }
    let origin = if vertical { rect.top() + len } else { rect.left() + INDICATOR + 2.0 };
    let seg = |ch: usize, a: f32, b: f32| -> Rect {
        let off = ch as f32 * (THICKNESS + GAP);
        if vertical {
            let x = rect.left() + off;
            Rect::from_min_max(Pos2::new(x, origin - b), Pos2::new(x + THICKNESS, origin - a))
        } else {
            let y = rect.top() + off;
            Rect::from_min_max(Pos2::new(origin + a, y), Pos2::new(origin + b, y + THICKNESS))
        }
    };
    let nominal = level_pos(len, WARNING_LEVEL);
    let warning = level_pos(len, ERROR_LEVEL);

    for ch in 0..n {
        // Fond : zones verte, jaune, rouge.
        p.rect_filled(seg(ch, 0.0, nominal), 0.0, c.bg[0]);
        p.rect_filled(seg(ch, nominal, warning), 0.0, c.bg[1]);
        p.rect_filled(seg(ch, warning, len), 0.0, c.bg[2]);

        // Crête (toute la barre en rouge pendant l'écrêtage).
        if d.clipping() {
            p.rect_filled(seg(ch, 0.0, len), 0.0, c.fg[2]);
        } else {
            let pp = level_pos(len, d.peak[ch]);
            if pp > 0.0 {
                p.rect_filled(seg(ch, 0.0, pp.min(nominal)), 0.0, c.fg[0]);
            }
            if pp > nominal {
                p.rect_filled(seg(ch, nominal, pp.min(warning)), 0.0, c.fg[1]);
            }
            if pp > warning {
                p.rect_filled(seg(ch, warning, pp.min(len)), 0.0, c.fg[2]);
            }
        }

        // Crête maintenue : un repère de 3 px de la couleur de sa zone.
        let hp = level_pos(len, d.peak_hold[ch]);
        if hp - 3.0 > 0.0 {
            let col = if hp >= warning {
                c.fg[2]
            } else if hp >= nominal {
                c.fg[1]
            } else {
                c.fg[0]
            };
            p.rect_filled(seg(ch, hp - 3.0, hp), 0.0, col);
        }

        // Moyenne (intégrée sur 300 ms) : un repère sombre.
        let mp = level_pos(len, d.magnitude[ch]);
        if mp - 3.0 >= 0.0 {
            p.rect_filled(seg(ch, mp - 3.0, mp), 0.0, c.magnitude);
        }

        // Témoin d'entrée : s'allume dès qu'un son arrive, même coupé.
        if !d.idle {
            let ip = d.input_hold[ch];
            let col = if ip.is_nan() || ip < MINIMUM_INPUT_LEVEL {
                c.bg[0]
            } else if ip < WARNING_LEVEL {
                c.fg[0]
            } else if ip < ERROR_LEVEL {
                c.fg[1]
            } else if ip < 0.0 {
                c.fg[2]
            } else {
                c.clip
            };
            let off = ch as f32 * (THICKNESS + GAP);
            let r = if vertical {
                Rect::from_min_size(
                    Pos2::new(rect.left() + off, rect.bottom() - INDICATOR),
                    egui::vec2(THICKNESS, INDICATOR),
                )
            } else {
                Rect::from_min_size(Pos2::new(rect.left(), rect.top() + off), egui::vec2(INDICATOR, THICKNESS))
            };
            p.rect_filled(r, 0.0, col);
        }
    }

    if ticks {
        // Graduations tous les 6 dB, ou tous les 12 si la place manque.
        let font = FontId::proportional(9.0);
        let step = if len / 10.0 >= if vertical { 13.0 } else { 26.0 } { 6 } else { 12 };
        let mut db = 0;
        while db >= MINIMUM_LEVEL as i32 {
            let pos = level_pos(len, db as f32);
            let text = db.to_string();
            if vertical {
                let x = rect.left() + extent + 2.0;
                let y = (origin - pos).round() + 0.5;
                p.line_segment([Pos2::new(x, y), Pos2::new(x + 3.0, y)], Stroke::new(1.0, ICON()));
                p.text(Pos2::new(x + 6.0, y), Align2::LEFT_CENTER, text, font.clone(), ICON());
            } else {
                let x = (origin + pos).round() - 0.5;
                let y = rect.top() + extent + 1.0;
                p.line_segment([Pos2::new(x, y), Pos2::new(x, y + 3.0)], Stroke::new(1.0, ICON()));
                let align = if db == 0 {
                    Align2::RIGHT_TOP
                } else if db == MINIMUM_LEVEL as i32 {
                    Align2::LEFT_TOP
                } else {
                    Align2::CENTER_TOP
                };
                p.text(Pos2::new(x + if db == 0 { 1.0 } else { 0.0 }, y + 3.0), align, text, font.clone(), ICON());
            }
            db -= step;
        }
    }
}

// ------------------------------------------------------------------ curseur

/// Pas d'un cran de molette sur un curseur de volume.
const WHEEL_STEP: f32 = 0.02;

fn wheel(ui: &egui::Ui, resp: &egui::Response) -> f32 {
    if !resp.hovered() {
        return 0.0;
    }
    let notches: f32 = ui.input(|i| {
        i.events
            .iter()
            .filter_map(|e| match e {
                egui::Event::MouseWheel { delta, .. } if delta.y != 0.0 => Some(delta.y.signum()),
                _ => None,
            })
            .sum()
    });
    // La molette règle le volume au lieu de faire défiler le bloc.
    ui.ctx().input_mut(|i| i.smooth_scroll_delta = Vec2::ZERO);
    notches * WHEEL_STEP
}

/// Curseur de volume ; renvoie la nouvelle déflexion si elle a changé.
/// Glisser, cliquer ou tourner la molette (comme dans OBS).
pub fn fader(ui: &mut egui::Ui, def: f32, size: Vec2, muted: bool, vertical: bool, tip: &str) -> Option<f32> {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let p = ui.painter();
    let a = if muted { 0.5 } else { 1.0 };
    let d = def.clamp(0.0, 1.0);
    // Le volume change aussitôt ; la poignée dessinée le rejoint en
    // douceur (clic, molette, fondu de scène), presque collée au glisser.
    let shown = smooth_value(ui.ctx(), resp.id.with("position"), d, resp.dragged());
    let grow = fade(ui.ctx(), resp.id.with("survol"), resp.hovered() || resp.dragged(), HOVER_TIME);
    // Rainure sombre de 4 px, partie remplie en bleu, poignée blanche
    // rectangulaire de 20 × 10 px (QSlider du thème Yami).
    let (track, handle) = if vertical {
        let track = Rect::from_center_size(rect.center(), egui::vec2(4.0, rect.height() - 20.0));
        let y = track.bottom() - track.height() * shown;
        p.rect_filled(track, 2.0, BACKGROUND());
        p.rect_filled(Rect::from_x_y_ranges(track.x_range(), y..=track.bottom()), 2.0, ACCENT().linear_multiply(a));
        let s = egui::vec2(10.0, 20.0) * (1.0 + 0.12 * grow);
        (track, Rect::from_center_size(Pos2::new(rect.center().x, y), s))
    } else {
        let track = Rect::from_center_size(rect.center(), egui::vec2(rect.width() - 20.0, 4.0));
        let x = track.left() + track.width() * shown;
        p.rect_filled(track, 2.0, BACKGROUND());
        p.rect_filled(Rect::from_x_y_ranges(track.left()..=x, track.y_range()), 2.0, ACCENT().linear_multiply(a));
        let s = egui::vec2(20.0, 10.0) * (1.0 + 0.12 * grow);
        (track, Rect::from_center_size(Pos2::new(x, rect.center().y), s))
    };
    let knob = if resp.dragged() {
        Color32::from_rgb(0xd2, 0xd2, 0xd2)
    } else if resp.hovered() {
        Color32::from_rgb(0xb4, 0xb4, 0xb4)
    } else {
        Color32::WHITE
    };
    p.rect_filled(handle, 4.0, knob);
    let mut out = match resp.interact_pointer_pos() {
        Some(pos) if resp.dragged() || resp.clicked() => Some(if vertical {
            ((track.bottom() - pos.y) / track.height()).clamp(0.0, 1.0)
        } else {
            ((pos.x - track.left()) / track.width()).clamp(0.0, 1.0)
        }),
        _ => None,
    };
    let w = wheel(ui, &resp);
    if w != 0.0 {
        out = Some((d + w).clamp(0.0, 1.0));
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip);
    out
}

/// Position dessinée d'une valeur qui change : elle rejoint `target` en
/// 0,15 s (0,05 s quand on la tient à la souris), sortie en douceur.
pub fn smooth_value(ctx: &egui::Context, id: egui::Id, target: f32, held: bool) -> f32 {
    let secs = if held { 0.05 } else { 0.15 };
    ctx.animate_value_with_time(id, target, motion_time(secs))
}

// --------------------------------------------------------------- navigation

/// Une entrée de la barre latérale : l'icône dans la colonne de gauche, le
/// nom à droite quand la barre est ouverte (`open` de 0 à 1). Survolée,
/// elle s'allume et son icône grossit ; active, elle prend la couleur
/// principale et son icône devient pleine. `glyphs` : au repos, active.
pub fn nav_item(
    ui: &mut egui::Ui,
    open: f32,
    glyphs: (&str, &str),
    label: &str,
    active: bool,
    tip: &str,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 38.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, active, label));
    let p = ui.painter();
    let ctx = ui.ctx();
    let h = fade(ctx, resp.id.with("survol"), resp.hovered(), HOVER_TIME);
    let a = fade(ctx, resp.id.with("actif"), active, SELECT_TIME);
    let down = fade(ctx, resp.id.with("appui"), resp.is_pointer_button_down_on(), 0.06);
    let tile = rect.shrink2(egui::vec2(8.0, 1.0)).shrink(down);
    if h > 0.0 || a > 0.0 {
        if h > 0.0 {
            let glow = egui::Shadow { offset: [0, 0], blur: 10, spread: 0, color: ACCENT().gamma_multiply(0.35 * h) };
            p.add(glow.as_shape(tile, 8.0));
        }
        let fill = mix(HOVER_BG().gamma_multiply(h), mix(PRIMARY(), ACCENT(), 0.35 * h), a);
        let edge = mix(HOVER_EDGE().gamma_multiply(h), ACCENT(), a);
        p.rect(tile, 8.0, fill, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
    }
    // Repère de la page active : il grandit depuis le centre.
    if a > 0.0 {
        let bar = Rect::from_center_size(Pos2::new(rect.left() + 2.0, rect.center().y), egui::vec2(3.0, 22.0 * a));
        p.rect_filled(bar, 1.5, ACCENT_LIGHT());
    }
    let color = mix(mix(ICON(), TITLE(), h), ON_PRIMARY(), a);
    let size = 19.0 + 2.5 * h - 1.0 * down;
    let at = Pos2::new(rect.left() + crate::nav::CLOSED / 2.0, rect.center().y);
    let (idle, full) = glyphs;
    if active {
        p.text(at, Align2::CENTER_CENTER, full, solid(size), color);
    } else {
        p.text(at, Align2::CENTER_CENTER, idle, FontId::proportional(size), color);
    }
    if open > 0.05 {
        let c = mix(mix(PARAGRAPH(), TITLE(), h), ON_PRIMARY(), a).gamma_multiply(open);
        let clip = Rect::from_min_max(Pos2::new(rect.left() + 46.0, rect.top()), tile.right_bottom());
        let font = if active { medium(13.5) } else { text_font(13.5) };
        let x = rect.left() + crate::nav::CLOSED - 6.0 + 3.0 * h;
        p.with_clip_rect(clip).text(Pos2::new(x, rect.center().y), Align2::LEFT_CENTER, label, font, c);
    }
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if open < 0.5 { resp.on_hover_text(tip) } else { resp }
}

#[cfg(test)]
mod tests {
    use super::{level_pos, smooth_value};
    use eframe::egui;

    #[test]
    fn poignee_qui_rejoint_sa_valeur() {
        let ctx = egui::Context::default();
        let id = egui::Id::unique("essai");
        let mut seen = Vec::new();
        for (i, target) in [0.2_f32, 0.8, 0.8, 0.8, 0.8, 0.8, 0.8].into_iter().enumerate() {
            let input = egui::RawInput { time: Some(i as f64 * 0.05), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| seen.push(smooth_value(ui.ctx(), id, target, false)));
            out.textures_delta.clear();
        }
        // Première valeur posée telle quelle, puis un glissé qui monte sans
        // dépasser et arrive au bout de 0,15 s.
        assert_eq!(seen[0], 0.2);
        assert!(seen[2] > 0.2 && seen[2] < 0.8, "{seen:?}");
        assert!(seen.windows(2).all(|w| w[1] >= w[0]));
        assert_eq!(*seen.last().unwrap(), 0.8);
    }

    #[test]
    fn echelle_du_vumetre() {
        // -60 dB au début, 0 dB au bout, -20 dB aux deux tiers.
        assert_eq!(level_pos(300.0, -60.0), 0.0);
        assert_eq!(level_pos(300.0, 0.0), 300.0);
        assert_eq!(level_pos(300.0, -20.0), 200.0);
        // Au-delà de 0 dB on reste au bout ; le silence n'a pas de position.
        assert_eq!(level_pos(300.0, 6.0), 300.0);
        assert_eq!(level_pos(300.0, f32::NEG_INFINITY), f32::NEG_INFINITY);
        assert_eq!(level_pos(300.0, f32::NAN), f32::NEG_INFINITY);
    }
}
