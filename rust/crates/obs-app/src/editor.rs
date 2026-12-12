//! L'éditeur : l'aperçu (ou, en mode studio, l'aperçu et le programme côte
//! à côte avec le bouton de transition), puis la barre de l'élément choisi
//! (position, taille, rotation, rognage), comme la barre de contexte d'OBS.

use crate::App;
use crate::preview::{self, quad_contains};
use crate::theme::*;
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, Vec2};
use egui_phosphor::regular as icon;
use obs_scene::Affine2;

impl App {
    /// Dessine une scène dans `area` ; `interactive` : survol et sélection.
    /// Renvoie le cadre de l'élément choisi.
    pub(crate) fn canvas(
        &mut self,
        ui: &mut egui::Ui,
        area: Rect,
        scene_name: &str,
        interactive: bool,
        id: &str,
        output: bool,
    ) -> Option<Affine2> {
        let Ok(l) = &self.loaded else { return None };
        // Une scène du canevas vertical s'édite à sa taille, et montre
        // ce qu'elle est (pas le programme principal).
        let base = l.scene_canvas(scene_name);
        let output = output && l.canvas_of(scene_name).is_none();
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
        // Rendu du moteur vidéo, si le GPU est là.
        // `output` : la sortie du programme, avec la transition en cours.
        let rendered = self
            .video
            .as_mut()
            .and_then(|v| if output { v.output(ui.ctx(), l) } else { v.scene(ui.ctx(), l, scene_name) });
        if let Some(tex) = rendered {
            painter.with_clip_rect(canvas).image(
                tex,
                canvas,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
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
            content: rendered.is_none(),
            video_sizes: if rendered.is_some() { self.video.as_ref().map(|v| v.sizes()) } else { None },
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
        ui.painter().rect_filled(avail, 0.0, WRAPPER());
        if self.loaded.is_err() {
            let msg = match (&self.dir, &self.loaded) {
                (None, _) => "Dossier de configuration d'OBS introuvable (%APPDATA%\\obs-studio).".to_owned(),
                (_, Err(e)) => format!("Collection illisible : {e}"),
                _ => String::new(),
            };
            ui.painter().text(avail.center(), Align2::CENTER_CENTER, msg, FontId::proportional(15.0), ICON());
            return;
        }
        // Barre d'outils Sources, même sans source choisie (comme OBS).
        let bar = if self.view.context_bar { 44.0 } else { 0.0 };
        // Sous l'aperçu, la barre de zoom ; à droite, le défilement vertical
        // (`previewXContainer`, `previewYScrollBar`).
        let (zoom_h, side_w) = (30.0, 14.0);
        let full = Rect::from_min_max(avail.min, Pos2::new(avail.right(), avail.bottom() - bar));
        let area = Rect::from_min_max(full.min, Pos2::new(full.right() - side_w, full.bottom() - zoom_h));
        let zoom_rect = Rect::from_min_max(Pos2::new(full.left(), area.bottom()), full.max);
        let side = Rect::from_min_max(Pos2::new(area.right(), full.top()), Pos2::new(full.right(), area.bottom()));
        let (scene, program) = (self.scene.clone(), self.program.clone());
        // Scène du canevas vertical : un seul aperçu, le mode studio reste
        // celui du programme principal.
        let vertical = self.loaded.as_ref().is_ok_and(|l| l.canvas_of(&scene).is_some());
        let studio = self.studio && !vertical;

        // Le cadre rendu ne sert plus qu'au dessin ; la barre n'en a pas besoin.
        let _frame = if self.view.performance {
            self.performance_card(ui, area);
            None
        } else if !studio && !self.view.preview {
            self.preview_disabled(ui, area);
            None
        } else if studio {
            // Côte à côte, ou l'un au-dessus de l'autre (`StudioPortraitLayout`).
            let mid = if self.general.studio.portrait { 190.0 } else { 170.0 };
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
                        p.circle_filled(Pos2::new(x + 4.0, y), 4.0, WARNING());
                        x += 14.0;
                    }
                    let g = p.layout_no_wrap(
                        format!("{title} : {name}"),
                        medium(13.0),
                        if live { TITLE() } else { PARAGRAPH() },
                    );
                    p.galley(Pos2::new(x, y - g.size().y / 2.0), g, TITLE());
                }
            }
            let top = if opts.labels { 32.0 } else { 8.0 };
            let inner = |r: Rect| Rect::from_min_max(r.min + Vec2::new(8.0, top), r.max - Vec2::new(8.0, 8.0));
            let f = self.canvas(ui, inner(left), &scene, true, "apercu", false);
            self.canvas(ui, inner(right), &program, false, "programme", true);
            // Clic droit sur le programme (`ProgramViewContextMenuRequested`).
            let mut pcmd = None;
            ui.interact(inner(right), ui.scope_id().with("programme-menu"), Sense::click()).context_menu(|ui| {
                ui.set_min_width(240.0);
                crate::projector::projector_menu(
                    ui,
                    "Ouvrir le projecteur pour le Programme",
                    crate::projector::ProjKind::Program,
                    &mut pcmd,
                );
                ui.separator();
                if ui.button(format!("{}  Capture d'écran (programme)", icon::CAMERA)).clicked() {
                    pcmd = Some(crate::edit::Cmd::Screenshot(None));
                }
            });
            if let Some(c) = pcmd {
                self.run(c);
            }

            // Entre les deux : bouton Transition, options, transitions
            // rapides et barre en T (`CreateProgramOptions`).
            let mid_rect = if opts.portrait {
                Rect::from_center_size(area.center(), Vec2::new(area.width().min(320.0), mid))
            } else {
                Rect::from_center_size(area.center(), Vec2::new(mid, area.height().min(420.0)))
            };
            self.program_options(ui, mid_rect);
            f
        } else {
            // Marge haute : place pour la poignée de rotation au-dessus du cadre.
            let inner = Rect::from_min_max(area.min + Vec2::new(12.0, 30.0), area.max - Vec2::new(12.0, 12.0));
            self.canvas(ui, inner, &scene, true, "apercu", true)
        };

        // Indication discrète : une source de la scène n'a pas encore
        // d'image (captures, média, navigateur…).
        if let Some(missing) = self.unrendered_sources(&scene) {
            let painter = ui.painter();
            let text = format!("{}  Sans image pour l'instant : {missing}", icon::INFO);
            // Pastille sombre posée sur l'aperçu : texte clair quel que soit
            // le thème.
            let ink = Color32::from_rgb(0xe1, 0xe1, 0xe1);
            let g = painter.layout_no_wrap(text, text_font(12.0), ink);
            let r = Rect::from_min_size(
                Pos2::new(avail.right() - g.size().x - 34.0, avail.top() + (if studio { 4.0 } else { 22.0 })),
                g.size() + egui::vec2(14.0, 8.0),
            );
            painter.rect_filled(r, 4.0, Color32::from_rgba_unmultiplied(9, 22, 29, 210));
            painter.galley(r.min + egui::vec2(7.0, 4.0), g, ink);
            ui.interact(r, ui.scope_id().with("info-apercu"), Sense::hover()).on_hover_text(
                "Images, couleurs, textes, scènes imbriquées et groupes sont rendus par le moteur vidéo ; ces                  sources-là montrent leur cadre en attendant leur capture ou leur lecture.",
            );
        }

        if (studio || self.view.preview) && !self.view.performance {
            self.zoom_bar(ui, zoom_rect, side);
        }
        if bar > 0.0 {
            let br = Rect::from_min_max(Pos2::new(avail.left(), avail.bottom() - bar), avail.max);
            self.context_bar(ui, br);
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
        let base = l.scene_canvas(&self.scene);
        let base = (base.width, base.height);
        let spacers = g::spacers(&item, &frame, group_rot, base, self.zoom.amount);
        g::draw_spacers(painter, &spacers, canvas, crate::a11y::colors().selection);
    }

    /// Aperçu désactivé : le message d'OBS, et son clic droit pour le
    /// réactiver (`previewDisabledWidget`).
    /// Mode performance : pas d'aperçu, un rappel et de quoi en sortir.
    fn performance_card(&mut self, ui: &mut egui::Ui, area: Rect) {
        let p = ui.painter();
        p.text(
            area.center() - Vec2::new(0.0, 46.0),
            Align2::CENTER_CENTER,
            icon::GAUGE,
            FontId::proportional(36.0),
            ACCENT(),
        );
        p.text(area.center() - Vec2::new(0.0, 6.0), Align2::CENTER_CENTER, "Mode performance", medium(16.0), TITLE());
        p.text(
            area.center() + Vec2::new(0.0, 18.0),
            Align2::CENTER_CENTER,
            "Les aperçus sont coupés pour soulager la carte graphique ; le direct et l'enregistrement continuent.",
            FontId::proportional(13.0),
            PARAGRAPH(),
        );
        let b = Rect::from_center_size(area.center() + Vec2::new(0.0, 56.0), Vec2::new(220.0, 30.0));
        if ui.put(b, egui::Button::new("Quitter le mode performance")).clicked() {
            self.set_view(crate::view::ViewOptions { performance: false, ..self.view });
        }
    }

    fn preview_disabled(&mut self, ui: &mut egui::Ui, area: Rect) {
        let p = ui.painter();
        p.text(
            area.center() - Vec2::new(0.0, 16.0),
            Align2::CENTER_CENTER,
            icon::EYE_SLASH,
            FontId::proportional(34.0),
            ICON(),
        );
        p.text(
            area.center() + Vec2::new(0.0, 20.0),
            Align2::CENTER_CENTER,
            "L'aperçu est actuellement désactivé",
            medium(14.0),
            PARAGRAPH(),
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
        if self.can_edit() && self.loaded.is_ok() {
            // `AddSource` : ouvre le dialogue « Ajouter une Source ».
            if ui.button(format!("{}  Ajouter une source", icon::PLUS)).clicked() {
                cmd = Some(crate::edit::Cmd::AddSourceDialog);
            }
            ui.separator();
        }
        // Le mode studio garde l'aperçu allumé (`IsPreviewProgramMode`).
        let mut on = self.view.preview;
        if ui.add_enabled(!self.studio, egui::Checkbox::new(&mut on, "Activer l'aperçu")).changed() {
            self.set_view(crate::view::ViewOptions { preview: on, ..self.view });
        }
        self.lock_preview_toggle(ui);
        self.scaling_menu(ui);
        ui.separator();
        crate::projector::projector_menu(
            ui,
            "Ouvrir le projecteur pour la Prévisualisation",
            crate::projector::ProjKind::Preview,
            &mut cmd,
        );
        ui.separator();
        // `ScreenshotScene` : la scène courante (l'aperçu en mode studio).
        let scene_uuid = self.loaded.as_ref().ok().and_then(|l| l.scene(&self.scene)).map(|(s, _)| s.uuid.clone());
        if ui
            .add_enabled(scene_uuid.is_some(), egui::Button::new(format!("{}  Capture d'écran (aperçu)", icon::CAMERA)))
            .clicked()
        {
            cmd = Some(crate::edit::Cmd::Screenshot(scene_uuid));
        }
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
}

/// Types que le moteur vidéo rend.
const RENDERED: [&str; 15] = [
    "color_source",
    "image_source",
    "text_gdiplus",
    "slideshow",
    "ffmpeg_source",
    "vlc_source",
    "scene",
    "group",
    crate::source_clone::ID,
    crate::gradient_source::ID,
    crate::replay_source::ID,
    crate::downstream_keyer::OUTPUT_ID,
    crate::stroke_glow::STROKE_SOURCE,
    crate::stroke_glow::GLOW_SOURCE,
    crate::stroke_glow::SHADOW_SOURCE,
];
/// Sources sans image.
const AUDIO_ONLY: [&str; 3] = ["wasapi_input_capture", "wasapi_output_capture", "wasapi_process_output_capture"];

impl App {
    /// La source a une image : le moteur vidéo l'a rendue avec une taille
    /// (captures, médias, navigateur, webcam…), ou, sans moteur, elle est
    /// dessinée ici.
    fn has_image(&self, src: &obs_scene::Source) -> bool {
        match &self.video {
            Some(v) => v.sizes().get(&src.uuid).is_some_and(|&(w, h)| w > 0 && h > 0),
            None => RENDERED.contains(&src.id.as_str()),
        }
    }

    /// Noms des types de sources visibles de la scène (et de ses scènes
    /// imbriquées) qui n'ont pas encore d'image.
    fn unrendered_sources(&self, scene: &str) -> Option<String> {
        let l = self.loaded.as_ref().ok()?;
        let mut kinds: Vec<String> = Vec::new();
        let mut stack = vec![(scene.to_owned(), 0)];
        while let Some((name, depth)) = stack.pop() {
            let Some((_, sc)) = l.scene_or_group(&name) else { continue };
            for item in sc.items.iter().filter(|i| i.visible) {
                let Some(src) = l.source(&item.source_uuid) else { continue };
                if matches!(src.id.as_str(), "scene" | "group") && depth < 16 {
                    stack.push((src.name.clone(), depth + 1));
                } else if !AUDIO_ONLY.contains(&src.id.as_str()) && !self.has_image(src) {
                    let k = crate::model::type_label(&src.id).to_owned();
                    if !kinds.contains(&k) {
                        kinds.push(k);
                    }
                }
            }
        }
        (!kinds.is_empty()).then(|| kinds.join(", "))
    }
}
