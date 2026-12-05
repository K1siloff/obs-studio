//! L'éditeur : l'aperçu (ou, en mode studio, l'aperçu et le programme côte
//! à côte avec le bouton de transition), puis la barre de l'élément choisi
//! (position, taille, rotation, rognage), comme la barre de contexte d'OBS.

use crate::App;
use crate::docks::source_icon;
use crate::model::{self, Loaded};
use crate::preview::{self, quad_contains};
use crate::theme::*;
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, Vec2};
use egui_phosphor::regular as icon;
use obs_scene::{Affine2, Canvas, SceneItem};

/// Élément de ce nom de source dans la scène ou ses groupes, avec le
/// canevas qui le contient.
fn find_item<'a>(l: &'a Loaded, scene: &str, uuid: &str, depth: usize) -> Option<(&'a SceneItem, Canvas)> {
    let (_, s) = l.scene_or_group(scene)?;
    let canvas = s.canvas(l.base);
    for item in &s.items {
        if item.source_uuid == uuid {
            return Some((item, canvas));
        }
        if item.is_group
            && depth < 4
            && let Some(found) = find_item(l, &item.name, uuid, depth + 1)
        {
            return Some(found);
        }
    }
    None
}

fn num(v: f32, decimals: usize) -> String {
    format!("{v:.decimals$}").replace('.', ",")
}

impl App {
    /// Dessine une scène dans `area` ; `interactive` : survol et sélection.
    /// Renvoie le cadre de l'élément choisi.
    fn canvas(
        &mut self,
        ui: &mut egui::Ui,
        area: Rect,
        scene_name: &str,
        interactive: bool,
        id: &str,
    ) -> Option<Affine2> {
        let Ok(l) = &self.loaded else { return None };
        let base = l.base;
        let aspect = base.width as f32 / base.height.max(1) as f32;
        let mut size = Vec2::new(area.width(), area.width() / aspect);
        if size.y > area.height() {
            size = Vec2::new(area.height() * aspect, area.height());
        }
        let canvas = Rect::from_center_size(area.center(), size);
        let painter = ui.painter_at(area);
        painter.rect_filled(canvas, 0.0, Color32::BLACK);
        let screen = Affine2 {
            a: canvas.width() / base.width as f32,
            b: 0.0,
            c: 0.0,
            d: canvas.height() / base.height as f32,
            tx: canvas.left(),
            ty: canvas.top(),
        };
        let (_, scene) = l.scene(scene_name)?;
        let scene = scene.clone();
        let clipped = painter.with_clip_rect(canvas);
        let mut p = preview::Painter {
            ctx: ui.ctx(),
            painter: &clipped,
            loaded: l,
            textures: &mut self.textures,
            screen,
            selected: if interactive { self.selected.as_deref() } else { None },
            accent: ACCENT,
            labels: Vec::new(),
            hits: Vec::new(),
            selected_frame: None,
        };
        p.scene(&scene, scene.canvas(base), Affine2::IDENTITY, 0, true);
        let (hits, frame) = (p.hits, p.selected_frame);
        if !interactive {
            return None;
        }

        // Survol : un contour fin ; clic : choisit l'élément du dessus.
        let resp = ui.interact(canvas, ui.scope_id().with(id), Sense::click());
        let top = |pos: Pos2| hits.iter().rev().find(|(_, q)| quad_contains(q, pos));
        if let Some(pos) = resp.hover_pos()
            && let Some((uuid, q)) = top(pos)
            && self.selected.as_deref() != Some(uuid.as_str())
        {
            clipped.add(Shape::closed_line(q.to_vec(), Stroke::new(1.0, ACCENT.linear_multiply(0.6))));
        }
        if resp.clicked() {
            self.selected = resp.interact_pointer_pos().and_then(top).map(|(u, _)| u.clone());
        }
        frame
    }

    pub(crate) fn editor(&mut self, ui: &mut egui::Ui) {
        let avail = ui.available_rect_before_wrap();
        ui.painter().rect_filled(avail, 0.0, WRAPPER);
        if self.loaded.is_err() {
            let msg = match (&self.dir, &self.loaded) {
                (None, _) => "Dossier de configuration d'OBS introuvable (%APPDATA%\\obs-studio).".to_owned(),
                (_, Err(e)) => format!("Collection illisible : {e}"),
                _ => String::new(),
            };
            ui.painter().text(avail.center(), Align2::CENTER_CENTER, msg, FontId::proportional(15.0), ICON);
            return;
        }
        let bar = if self.selected.is_some() { 44.0 } else { 0.0 };
        let area = Rect::from_min_max(avail.min, Pos2::new(avail.right(), avail.bottom() - bar));
        let (scene, program) = (self.scene.clone(), self.program.clone());

        let frame = if self.studio {
            let mid = 76.0;
            let half = (area.width() - mid) / 2.0;
            let left = Rect::from_min_size(area.min, Vec2::new(half, area.height()));
            let right = Rect::from_min_size(Pos2::new(area.right() - half, area.top()), Vec2::new(half, area.height()));
            let p = ui.painter().clone();
            for (r, title, name, live) in [(left, "Aperçu", &scene, false), (right, "Programme", &program, true)] {
                let y = r.top() + 16.0;
                let mut x = r.left() + 12.0;
                if live {
                    p.circle_filled(Pos2::new(x + 4.0, y), 4.0, WARNING);
                    x += 14.0;
                }
                let g =
                    p.layout_no_wrap(format!("{title}  ·  {name}"), medium(13.0), if live { TITLE } else { PARAGRAPH });
                p.galley(Pos2::new(x, y - g.size().y / 2.0), g, TITLE);
            }
            let inner = |r: Rect| Rect::from_min_max(r.min + Vec2::new(8.0, 32.0), r.max - Vec2::new(8.0, 8.0));
            let f = self.canvas(ui, inner(left), &scene, true, "apercu");
            self.canvas(ui, inner(right), &program, false, "programme");

            // Bouton de transition entre les deux.
            let br = Rect::from_center_size(area.center(), Vec2::new(60.0, 74.0));
            let resp = ui.interact(br, ui.scope_id().with("transition"), Sense::click());
            let same = scene == program;
            let fill = if same {
                BORDER
            } else if resp.hovered() {
                ACCENT
            } else {
                ACCENT.linear_multiply(0.85)
            };
            p.rect_filled(br, 4.0, fill);
            let ink = if same { ICON } else { SECTION };
            p.text(
                br.center() - Vec2::new(0.0, 10.0),
                Align2::CENTER_CENTER,
                icon::ARROW_FAT_RIGHT,
                FontId::proportional(22.0),
                ink,
            );
            p.text(br.center() + Vec2::new(0.0, 18.0), Align2::CENTER_CENTER, "Transition", medium(11.0), ink);
            let (tname, tms) = match &self.loaded {
                Ok(l) => (l.transition.clone(), l.transition_ms),
                Err(_) => (String::new(), 0),
            };
            let tip = format!(
                "Passe « {scene} » au programme.\nTransition enregistrée : « {tname} », {tms} ms. Le changement est \
                 immédiat tant que le moteur vidéo (phase 4) ne dessine pas les transitions."
            );
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip).clicked() && !same {
                self.transition();
            }
            f
        } else {
            self.canvas(ui, area.shrink(12.0), &scene, true, "apercu")
        };

        // Indication discrète : le rendu vidéo n'est pas encore porté.
        let painter = ui.painter();
        let text = format!("{}  Aperçu sans rendu vidéo (phase 4)", icon::INFO);
        let g = painter.layout_no_wrap(text, FontId::proportional(12.0), PARAGRAPH);
        let r = Rect::from_min_size(
            Pos2::new(avail.right() - g.size().x - 34.0, avail.top() + (if self.studio { 4.0 } else { 22.0 })),
            g.size() + egui::vec2(14.0, 8.0),
        );
        painter.rect_filled(r, 4.0, Color32::from_rgba_unmultiplied(9, 22, 29, 210));
        painter.galley(r.min + egui::vec2(7.0, 4.0), g, PARAGRAPH);
        ui.interact(r, ui.scope_id().with("info-apercu"), Sense::hover()).on_hover_text(
            "Les images, les couleurs, les scènes imbriquées et les groupes sont placés par le moteur Rust avec le \
             calcul de transformation d'OBS. Les captures (jeu, fenêtre, caméra, navigateur) montrent leur cadre ou \
             leur point d'ancrage en attendant le moteur vidéo. Clique sur un élément pour le choisir.",
        );

        if bar > 0.0 {
            let br = Rect::from_min_max(Pos2::new(avail.left(), avail.bottom() - bar), avail.max);
            self.context_bar(ui, br, frame);
        }
    }

    /// Barre de l'élément choisi : nom, type et transformation.
    fn context_bar(&mut self, ui: &mut egui::Ui, rect: Rect, frame: Option<Affine2>) {
        let Ok(l) = &self.loaded else { return };
        let Some(uuid) = self.selected.clone() else { return };
        let Some(src) = l.source(&uuid) else { return };
        let Some((item, canvas)) = find_item(l, &self.scene, &uuid, 0) else { return };
        let p = ui.painter();
        let r = rect.shrink2(Vec2::new(12.0, 4.0));
        p.rect_filled(r, 4.0, SECTION);
        let y = r.center().y;
        let mut x = r.left() + 14.0;
        p.text(Pos2::new(x, y), Align2::LEFT_CENTER, source_icon(&src.id), FontId::proportional(16.0), ACCENT);
        x += 26.0;
        let g = p.layout_no_wrap(item.name.clone(), medium(14.0), TITLE);
        let w = g.size().x;
        p.galley(Pos2::new(x, y - g.size().y / 2.0), g, TITLE);
        x += w + 10.0;
        let g = p.layout_no_wrap(model::type_label(&src.id).to_owned(), FontId::proportional(12.0), ICON);
        let w = g.size().x;
        p.galley(Pos2::new(x, y - g.size().y / 2.0), g, ICON);
        x += w + 22.0;

        let pos = item.absolute_pos(canvas);
        let mut fields: Vec<(&str, String)> = vec![("Position", format!("{} ; {}", num(pos.x, 0), num(pos.y, 0)))];
        match frame {
            Some(f) => {
                let (w, h) = (f.a.hypot(f.b), f.c.hypot(f.d));
                fields.push(("Taille", format!("{} × {}", num(w, 0), num(h, 0))));
            }
            None => fields.push(("Taille", "inconnue sans moteur vidéo".into())),
        }
        fields.push(("Rotation", format!("{} °", num(item.rot, 1))));
        let c = item.crop;
        if c.left != 0 || c.top != 0 || c.right != 0 || c.bottom != 0 {
            fields.push(("Rognage", format!("{} {} {} {}", c.left, c.top, c.right, c.bottom)));
        }
        if item.locked {
            fields.push(("", format!("{}  Verrouillé", icon::LOCK_SIMPLE)));
        }
        for (label, value) in fields {
            if !label.is_empty() {
                let g = p.layout_no_wrap(label.to_owned(), FontId::proportional(12.0), ICON);
                let w = g.size().x;
                p.galley(Pos2::new(x, y - g.size().y / 2.0), g, ICON);
                x += w + 6.0;
            }
            let g = p.layout_no_wrap(value, FontId::proportional(13.0), PARAGRAPH);
            let w = g.size().x;
            if x + w > r.right() - 10.0 {
                break;
            }
            p.galley(Pos2::new(x, y - g.size().y / 2.0), g, PARAGRAPH);
            x += w + 20.0;
        }
    }
}
