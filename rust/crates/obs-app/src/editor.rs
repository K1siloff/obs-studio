//! L'éditeur : l'aperçu (ou, en mode studio, l'aperçu et le programme côte
//! à côte avec le bouton de transition), puis la barre de l'élément choisi
//! (position, taille, rotation, rognage), comme la barre de contexte d'OBS.

use crate::App;
use crate::docks::source_icon;
use crate::model;
use crate::preview::{self, quad_contains};
use crate::theme::*;
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, Vec2};
use egui_phosphor::regular as icon;
use obs_scene::Affine2;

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
        let canvas = if interactive {
            // L'aperçu suit la mise à l'échelle choisie (`ResizePreview`) ;
            // la zone vaut la vue d'OBS moins sa marge `PREVIEW_EDGE_SIZE`.
            let ppp = ui.ctx().pixels_per_point();
            let e = crate::preview_zoom::EDGE;
            let view = ((area.width() * ppp) as i32 + e * 2, (area.height() * ppp) as i32 + e * 2);
            let (x, y, scale) = self.zoom.layout((base.width, base.height), view);
            let min = area.min + Vec2::new(x - e as f32, y - e as f32) / ppp;
            Rect::from_min_size(min, Vec2::new(base.width as f32, base.height as f32) * scale / ppp)
        } else {
            let aspect = base.width as f32 / base.height.max(1) as f32;
            let mut size = Vec2::new(area.width(), area.width() / aspect);
            if size.y > area.height() {
                size = Vec2::new(area.height() * aspect, area.height());
            }
            Rect::from_center_size(area.center(), size)
        };
        let painter = ui.painter_at(area);
        // Le débordement passe sous le canevas (`DrawOverflow` avant le rendu).
        let overflow_slot = painter.add(Shape::Noop);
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
            accent: crate::a11y::colors().selection,
            crop_color: crate::a11y::colors().crop,
            labels: Vec::new(),
            hits: Vec::new(),
            selected_frame: None,
            selected_parent: None,
            sizes: Vec::new(),
            boxes: Vec::new(),
        };
        p.scene(&scene, scene.canvas(base), Affine2::IDENTITY, 0, true);
        let (hits, frame, parent, sizes, boxes) = (p.hits, p.selected_frame, p.selected_parent, p.sizes, p.boxes);
        self.sizes.extend(sizes);
        if !interactive {
            return None;
        }
        self.preview_guides(ui, &painter, overflow_slot, &scene, canvas, screen, frame);

        // Survol : un contour fin. Clic : choisit l'élément du dessus ;
        // glisser : déplace, étire, rogne (Alt) ou tourne (xform.rs).
        // La zone et sa marge : les poignées dépassent du canevas, celle de
        // rotation de 22 points au-dessus.
        let zone = area.expand(26.0).intersect(ui.max_rect());
        let resp = ui.interact(zone, ui.scope_id().with(id), Sense::click_and_drag());
        self.last_screen = Some(screen);
        let top = |pos: Pos2| hits.iter().rev().find(|(_, q)| quad_contains(q, pos));
        if self.pdrag.is_none()
            && let Some(pos) = resp.hover_pos()
            && let Some((uuid, q)) = top(pos)
            && self.selected.as_deref() != Some(uuid.as_str())
        {
            clipped.add(Shape::closed_line(q.to_vec(), Stroke::new(1.0, crate::a11y::colors().hover)));
        }
        // Aperçu verrouillé : ni choix ni déplacement à la souris (`locked`).
        // Espace maintenu : zoom et défilement, rien d'autre.
        if self.zoom_input(ui, &resp) {
            return frame;
        }
        // Clic droit : le menu de l'aperçu (`CreateSourcePopupMenu`).
        if resp.secondary_clicked()
            && let Some(pos) = resp.interact_pointer_pos()
            && let Some((uuid, _)) = top(pos)
        {
            self.selected = Some(uuid.clone());
        }
        resp.context_menu(|ui| self.preview_menu(ui));
        let locked = self.doc.as_ref().is_some_and(|d| d.preview_locked());
        if resp.clicked() && !locked {
            let picked = resp.interact_pointer_pos().and_then(top).map(|(u, _)| u.clone());
            // Un clic dans l'élément choisi (même d'un groupe) le garde.
            let inside = frame.is_some_and(|f| {
                let q = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|(x, y)| {
                    let (x, y) = f.then(&screen).apply(x, y);
                    Pos2::new(x, y)
                });
                resp.interact_pointer_pos().is_some_and(|p| quad_contains(&q, p))
            });
            if !inside {
                self.selected = picked;
            }
        }
        // Double-clic sur un élément : ses propriétés (`OBSBasicPreview`).
        if resp.double_clicked()
            && let Some((uuid, _)) = resp.interact_pointer_pos().and_then(top)
        {
            let uuid = uuid.clone();
            self.run(crate::edit::Cmd::Properties(uuid));
        }
        if !locked {
            self.preview_mouse(ui, &resp, screen, &hits, frame, parent, &boxes);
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
        let bar = if self.selected.is_some() && self.view.context_bar { 44.0 } else { 0.0 };
        // Sous l'aperçu, la barre de zoom ; à droite, le défilement vertical
        // (`previewXContainer`, `previewYScrollBar`).
        let (zoom_h, side_w) = (30.0, 14.0);
        let full = Rect::from_min_max(avail.min, Pos2::new(avail.right(), avail.bottom() - bar));
        let area = Rect::from_min_max(full.min, Pos2::new(full.right() - side_w, full.bottom() - zoom_h));
        let zoom_rect = Rect::from_min_max(Pos2::new(full.left(), area.bottom()), full.max);
        let side = Rect::from_min_max(Pos2::new(area.right(), full.top()), Pos2::new(full.right(), area.bottom()));
        let (scene, program) = (self.scene.clone(), self.program.clone());

        let frame = if !self.studio && !self.view.preview {
            self.preview_disabled(ui, area);
            None
        } else if self.studio {
            // Côte à côte, ou l'un au-dessus de l'autre (`StudioPortraitLayout`).
            let mid = 76.0;
            let opts = self.general.studio;
            let (left, right) = if opts.portrait {
                let half = (area.height() - mid) / 2.0;
                (
                    Rect::from_min_size(area.min, Vec2::new(area.width(), half)),
                    Rect::from_min_size(Pos2::new(area.left(), area.bottom() - half), Vec2::new(area.width(), half)),
                )
            } else {
                let half = (area.width() - mid) / 2.0;
                (
                    Rect::from_min_size(area.min, Vec2::new(half, area.height())),
                    Rect::from_min_size(Pos2::new(area.right() - half, area.top()), Vec2::new(half, area.height())),
                )
            };
            let p = ui.painter().clone();
            // Étiquettes « Aperçu : … » et « Programme : … » (`StudioModeLabels`).
            if opts.labels {
                for (r, title, name, live) in [(left, "Aperçu", &scene, false), (right, "Programme", &program, true)] {
                    let y = r.top() + 16.0;
                    let mut x = r.left() + 12.0;
                    if live {
                        p.circle_filled(Pos2::new(x + 4.0, y), 4.0, WARNING);
                        x += 14.0;
                    }
                    let g = p.layout_no_wrap(
                        format!("{title} : {name}"),
                        medium(13.0),
                        if live { TITLE } else { PARAGRAPH },
                    );
                    p.galley(Pos2::new(x, y - g.size().y / 2.0), g, TITLE);
                }
            }
            let top = if opts.labels { 32.0 } else { 8.0 };
            let inner = |r: Rect| Rect::from_min_max(r.min + Vec2::new(8.0, top), r.max - Vec2::new(8.0, 8.0));
            let f = self.canvas(ui, inner(left), &scene, true, "apercu");
            self.canvas(ui, inner(right), &program, false, "programme");

            // Bouton de transition entre les deux (flèche vers le bas en
            // disposition verticale).
            let (bsize, arrow) = if opts.portrait {
                (Vec2::new(120.0, 56.0), icon::ARROW_FAT_DOWN)
            } else {
                (Vec2::new(60.0, 74.0), icon::ARROW_FAT_RIGHT)
            };
            let br = Rect::from_center_size(area.center(), bsize);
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
            p.text(br.center() - Vec2::new(0.0, 10.0), Align2::CENTER_CENTER, arrow, FontId::proportional(22.0), ink);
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
            // Marge haute : place pour la poignée de rotation au-dessus du cadre.
            let inner = Rect::from_min_max(area.min + Vec2::new(12.0, 30.0), area.max - Vec2::new(12.0, 12.0));
            self.canvas(ui, inner, &scene, true, "apercu")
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

        if self.studio || self.view.preview {
            self.zoom_bar(ui, zoom_rect, side);
        }
        if bar > 0.0 {
            let br = Rect::from_min_max(Pos2::new(avail.left(), avail.bottom() - bar), avail.max);
            self.context_bar(ui, br, frame);
        }
    }

    /// Débordement, zones sûres et guides d'espacement (Paramètres >
    /// Général > Aperçu), comme `RenderMain` : rien de tout ça quand
    /// l'aperçu est verrouillé, sauf les zones sûres.
    #[allow(clippy::too_many_arguments)]
    fn preview_guides(
        &mut self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        slot: egui::layers::ShapeIdx,
        scene: &obs_scene::Scene,
        canvas: Rect,
        screen: Affine2,
        frame: Option<Affine2>,
    ) {
        use crate::preview_guides as g;
        let o = self.general.preview;
        let locked = self.doc.as_ref().is_some_and(|d| d.preview_locked());
        let Ok(l) = &self.loaded else { return };
        if !locked && !o.overflow_hidden {
            let mut frames = Vec::new();
            let base = scene.canvas(l.base);
            g::overflow_frames(
                l,
                scene,
                base,
                Affine2::IDENTITY,
                self.selected.as_deref(),
                &self.sizes,
                o,
                0,
                &mut frames,
            );
            if !frames.is_empty() {
                if self.overflow_tex.is_none() {
                    self.overflow_tex = g::overflow_texture(ui.ctx());
                }
                if let Some(tex) = &self.overflow_tex {
                    painter.set(slot, g::overflow_shape(tex, &frames, &screen));
                }
            }
        }
        if o.safe_areas {
            g::safe_areas(painter, canvas, ui.ctx().pixels_per_point());
        }
        if locked || !o.spacing {
            return;
        }
        let Some(frame) = frame else { return };
        let Some((parent, id, _)) = self.selected_item() else { return };
        let Some((item, _)) = self.item_at(&parent, id) else { return };
        if item.locked {
            return;
        }
        // L'élément d'un groupe : la rotation du groupe compte, et un
        // groupe verrouillé coupe les guides.
        let mut group_rot = 0.0;
        if parent != self.scene
            && let Some(g) = scene.items.iter().find(|i| i.is_group && i.name == parent)
        {
            if g.locked {
                return;
            }
            group_rot = g.rot;
        }
        let base = (l.base.width, l.base.height);
        let spacers = g::spacers(&item, &frame, group_rot, base, self.zoom.amount);
        g::draw_spacers(painter, &spacers, canvas, crate::a11y::colors().selection);
    }

    /// Aperçu désactivé : le message d'OBS, et son clic droit pour le
    /// réactiver (`previewDisabledWidget`).
    fn preview_disabled(&mut self, ui: &mut egui::Ui, area: Rect) {
        let p = ui.painter();
        p.text(
            area.center() - Vec2::new(0.0, 16.0),
            Align2::CENTER_CENTER,
            icon::EYE_SLASH,
            FontId::proportional(34.0),
            ICON,
        );
        p.text(
            area.center() + Vec2::new(0.0, 20.0),
            Align2::CENTER_CENTER,
            "L'aperçu est actuellement désactivé",
            medium(14.0),
            PARAGRAPH,
        );
        let resp = ui.interact(area, ui.scope_id().with("apercu-desactive"), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, "L'aperçu est actuellement désactivé"));
        resp.context_menu(|ui| {
            let mut on = false;
            if ui.checkbox(&mut on, "Activer l'aperçu").changed() {
                self.set_view(crate::view::ViewOptions { preview: true, ..self.view });
                ui.close();
            }
        });
    }

    /// « Verrouiller la prévisualisation » (menu Édition et menu de
    /// l'aperçu) : rangé dans la collection, sans étape d'annulation.
    pub(crate) fn lock_preview_toggle(&mut self, ui: &mut egui::Ui) {
        let mut locked = self.doc.as_ref().is_some_and(|d| d.preview_locked());
        if ui
            .add_enabled(self.doc.is_some(), egui::Checkbox::new(&mut locked, "Verrouiller la prévisualisation"))
            .changed()
            && let Some(d) = self.doc.as_mut()
        {
            d.set_preview_locked(locked);
        }
    }

    /// Le menu de l'aperçu (`CreateSourcePopupMenu` avec `preview`) :
    /// ajouter une source, activer et verrouiller l'aperçu, mise à
    /// l'échelle, puis le menu de l'élément choisi.
    fn preview_menu(&mut self, ui: &mut egui::Ui) {
        ui.set_min_width(240.0);
        let mut cmd = None;
        if self.can_edit()
            && let Ok(l) = &self.loaded
        {
            let existing = crate::docks::addable_sources(l, &self.scene);
            ui.menu_button(format!("{}  Ajouter une source", icon::PLUS), |ui| {
                crate::edit::add_source_menu(ui, &existing, &mut cmd)
            });
            ui.separator();
        }
        // Le mode studio garde l'aperçu allumé (`IsPreviewProgramMode`).
        let mut on = self.view.preview;
        if ui.add_enabled(!self.studio, egui::Checkbox::new(&mut on, "Activer l'aperçu")).changed() {
            self.set_view(crate::view::ViewOptions { preview: on, ..self.view });
        }
        self.lock_preview_toggle(ui);
        self.scaling_menu(ui);
        if self.can_edit()
            && let Some((scene, id, _)) = self.selected_item()
            && let Some((item, _)) = self.item_at(&scene, id)
            && let Ok(l) = &self.loaded
        {
            ui.separator();
            let src = l.source(&item.source_uuid);
            crate::edit::item_menu(
                ui,
                &scene,
                id,
                &item.name,
                &item.source_uuid,
                item.visible,
                item.locked,
                (item.is_group, item.in_group),
                crate::item_color::ItemColor::of(&item),
                src.map(|s| (&item, s, crate::item_transition::frontend_ms(l.transition_ms))),
                &self.clip(),
                src.map_or(0, |s| s.filters.len()),
                &mut cmd,
            );
        }
        if let Some(c) = cmd {
            self.run(c);
        }
    }

    /// Barre de l'élément choisi : nom, type, puis position, taille et
    /// rotation modifiables (au glisser ou au clavier), comme la fenêtre
    /// Transformer d'OBS ; le bouton ouvre la fenêtre complète.
    fn context_bar(&mut self, ui: &mut egui::Ui, rect: Rect, _frame: Option<Affine2>) {
        let Ok(l) = &self.loaded else { return };
        let Some(uuid) = self.selected.clone() else { return };
        let Some(src) = l.source(&uuid) else { return };
        let Some((scene, id, _)) = self.selected_item() else { return };
        let Some((item, canvas)) = self.item_at(&scene, id) else { return };
        let (src_id, type_label) = (src.id.clone(), model::type_label(&src.id).to_owned());
        let r = rect.shrink2(Vec2::new(12.0, 4.0));
        ui.painter().rect_filled(r, 4.0, SECTION);
        let size = self.sizes.get(&uuid).copied();
        let editable = self.can_edit() && !item.locked;
        let mut changed = None;
        let mut open = false;
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(r.shrink2(Vec2::new(14.0, 0.0)))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        child.spacing_mut().item_spacing.x = 6.0;
        child.label(egui::RichText::new(source_icon(&src_id)).size(16.0).color(ACCENT));
        child.add_space(4.0);
        child.label(egui::RichText::new(&item.name).font(medium(14.0)).color(TITLE));
        child.label(egui::RichText::new(type_label).size(12.0).color(ICON));
        child.add_space(18.0);
        child.add_enabled_ui(editable, |ui| {
            changed = Self::transform_fields(ui, &item, canvas, size);
        });
        if item.locked {
            child.add_space(10.0);
            child.label(egui::RichText::new(format!("{}  Verrouillé", icon::LOCK_SIMPLE)).size(12.0).color(INFO));
        }
        child.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if crate::widgets::icon_button(ui, icon::SLIDERS_HORIZONTAL, ICON, "Éditer la transformation (Ctrl+E)")
                .clicked()
            {
                open = true;
            }
        });
        if open {
            self.transform_open = true;
        }
        if let Some(info) = changed
            && let Some(doc) = self.doc.as_mut()
        {
            let label = format!("Transformer la source dans « {} »", self.scene);
            doc.edit_item(&label, &scene, id, |it, c| it.set_info(&info, c));
            self.refresh();
        }
    }
}
