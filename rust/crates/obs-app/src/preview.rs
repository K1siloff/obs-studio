//! Aperçu d'une scène : chaque élément est placé avec la transformation du
//! moteur (`SceneItem::transform`, portée d'`update_item_transform`).
//!
//! Ce qui a une image sans moteur vidéo est dessiné : images, couleurs,
//! scènes imbriquées. Les autres sources (captures, navigateur, texte…)
//! n'ont pas encore de rendu : on montre leur cadre quand leur taille est
//! connue, sinon leur point d'ancrage.

use crate::model::Loaded;
use eframe::egui::{self, Color32, ColorImage, FontId, Mesh, Pos2, Rect, Shape, Stroke, TextureHandle, TextureOptions};
use egui_phosphor::regular as icon;
use obs_scene::{Affine2, BoundsType, Canvas, Scene, SceneItem, Source};
use std::collections::HashMap;
use std::path::Path;

/// Une image chargée : sa texture et sa taille.
type LoadedImage = (TextureHandle, (u32, u32));

/// Images déjà chargées (chemin → texture et taille, ou `None` si illisible).
#[derive(Default)]
pub struct Textures {
    map: HashMap<String, Option<LoadedImage>>,
}

impl Textures {
    fn get(&mut self, ctx: &egui::Context, path: &str) -> Option<&(TextureHandle, (u32, u32))> {
        if !self.map.contains_key(path) {
            let loaded = load_image(ctx, Path::new(path));
            self.map.insert(path.to_owned(), loaded);
        }
        self.map.get(path).and_then(Option::as_ref)
    }

    pub fn clear(&mut self) {
        self.map.clear();
    }
}

fn load_image(ctx: &egui::Context, path: &Path) -> Option<(TextureHandle, (u32, u32))> {
    let img = image::open(path).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    let color = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw());
    let tex = ctx.load_texture(path.to_string_lossy(), color, TextureOptions::LINEAR);
    Some((tex, (w, h)))
}

/// Ce qu'on sait dessiner d'une source.
enum Look {
    Image(TextureHandle),
    Color(Color32),
    Scene(String),
    Frame(&'static str),
    /// Rendue par le moteur vidéo, sans équivalent ici (texte, diaporama).
    Rendered,
}

/// Couleur d'OBS (`0xAABBGGRR`).
fn obs_color(c: i64) -> Color32 {
    let c = c as u32;
    Color32::from_rgba_unmultiplied(c as u8, (c >> 8) as u8, (c >> 16) as u8, (c >> 24) as u8)
}

pub struct Painter<'a> {
    pub ctx: &'a egui::Context,
    pub painter: &'a egui::Painter,
    pub loaded: &'a Loaded,
    pub textures: &'a mut Textures,
    /// Canevas principal vers l'écran.
    pub screen: Affine2,
    pub selected: Option<&'a str>,
    pub accent: Color32,
    /// Côtés rognés du cadre choisi (`GetCropColor`), en tirets.
    pub crop_color: Color32,
    /// Étiquettes déjà posées, pour ne pas les superposer.
    pub labels: Vec<Rect>,
    /// Zones cliquables des éléments du premier niveau, dans l'ordre de
    /// dessin (le dernier est au-dessus) : identifiant de la source et
    /// quadrilatère à l'écran.
    pub hits: Vec<(String, [Pos2; 4])>,
    /// Cadre de l'élément choisi, dans le canevas principal.
    pub selected_frame: Option<Affine2>,
    /// Canevas de la scène de l'élément choisi vers le canevas principal,
    /// et ce canevas.
    pub selected_parent: Option<(Affine2, Canvas)>,
    /// Tailles connues des sources dessinées.
    pub sizes: Vec<(String, (u32, u32))>,
    /// Cadres englobants des éléments du premier niveau, dans le canevas
    /// (magnétisme entre sources) : source, haut gauche, bas droit.
    pub boxes: Vec<(String, obs_data::Vec2, obs_data::Vec2)>,
    /// Images et couleurs dessinées ici ; faux quand le moteur vidéo a
    /// déjà rendu la scène (il ne reste que cadres, étiquettes et sélection).
    pub content: bool,
    /// Tailles des sources rendues par le moteur vidéo, filtres compris.
    pub video_sizes: Option<&'a std::collections::HashMap<String, (u32, u32)>>,
}

/// Le point est-il dans le quadrilatère convexe (sens quelconque) ?
pub fn quad_contains(q: &[Pos2; 4], p: Pos2) -> bool {
    let mut sign = 0.0f32;
    for i in 0..4 {
        let (a, b) = (q[i], q[(i + 1) % 4]);
        let cross = (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
        if cross != 0.0 {
            if sign == 0.0 {
                sign = cross.signum();
            } else if cross.signum() != sign {
                return false;
            }
        }
    }
    true
}

impl Painter<'_> {
    fn to_screen(&self, t: &Affine2, x: f32, y: f32) -> Pos2 {
        let (x, y) = t.then(&self.screen).apply(x, y);
        Pos2::new(x, y)
    }

    /// Taille et rendu d'une source, s'ils sont connus ; la taille du
    /// moteur vidéo (filtres compris) l'emporte.
    fn look(&mut self, src: &Source) -> Option<((u32, u32), Look)> {
        let base = self.base_look(src);
        match self.video_sizes.and_then(|m| m.get(&src.uuid)) {
            // Un périphérique rendu par le moteur montre son image, pas le
            // cadre d'attente.
            Some(&size) => Some((
                size,
                match base {
                    Some((_, Look::Frame(_))) if matches!(src.id.as_str(), "dshow_input" | "browser_source") => {
                        Look::Rendered
                    }
                    b => b.map_or(Look::Rendered, |(_, l)| l),
                },
            )),
            None => base,
        }
    }

    fn base_look(&mut self, src: &Source) -> Option<((u32, u32), Look)> {
        let s = &src.settings;
        match src.id.as_str() {
            "scene" | "group" => {
                let (_, scene) = self.loaded.scene_or_group(&src.name)?;
                let c = scene.size(self.loaded.base);
                Some(((c.width, c.height), Look::Scene(src.name.clone())))
            }
            "image_source" => {
                let (tex, size) = self.textures.get(self.ctx, s.get_string("file"))?;
                Some((*size, Look::Image(tex.clone())))
            }
            "color_source" => {
                // Valeurs par défaut de chaque version (`color-source.c`).
                let (dc, dw, dh) = match src.versioned_id.as_str() {
                    "color_source" => (0xFFFF_FFFF, 400, 400),
                    "color_source_v2" => (0xFFFF_FFFF, 1920, 1080),
                    _ => (0xFFD1_D1D1, 1920, 1080),
                };
                let get = |k: &str, d: i64| if s.has_user_value(k) { s.get_int(k) } else { d };
                let size = (get("width", dw).max(0) as u32, get("height", dh).max(0) as u32);
                Some((size, Look::Color(obs_color(get("color", dc)))))
            }
            "dshow_input" => {
                // Résolution choisie (`res_type` 1), sinon la dernière que le
                // périphérique a donnée, toutes deux enregistrées par OBS.
                let res = if s.get_int("res_type") == 1 {
                    s.get_string("resolution")
                } else {
                    s.get_string("last_resolution")
                };
                let (w, h) = res.split_once('x')?;
                let size = (w.trim().parse().ok()?, h.trim().parse().ok()?);
                Some((size, Look::Frame(icon::VIDEO_CAMERA)))
            }
            "browser_source" => {
                let w = if s.has_user_value("width") { s.get_int("width") } else { 800 };
                let h = if s.has_user_value("height") { s.get_int("height") } else { 600 };
                Some(((w.max(0) as u32, h.max(0) as u32), Look::Frame(icon::GLOBE)))
            }
            _ => None,
        }
    }

    /// Dessine une source seule, ajustée dans `rect` (aperçu de la fenêtre
    /// Propriétés). Faux si elle n'a pas encore de rendu.
    pub fn source_fit(&mut self, src: &Source, rect: Rect) -> bool {
        let Some(((w, h), look)) = self.look(src) else { return false };
        if w == 0 || h == 0 {
            return false;
        }
        let k = (rect.width() / w as f32).min(rect.height() / h as f32);
        let size = egui::vec2(w as f32 * k, h as f32 * k);
        let r = Rect::from_center_size(rect.center(), size);
        match look {
            Look::Image(tex) => {
                self.painter.image(tex.id(), r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
            }
            Look::Color(c) => {
                self.painter.rect_filled(r, 0.0, c);
            }
            Look::Scene(name) => {
                let Some((_, inner)) = self.loaded.scene_or_group(&name) else { return false };
                let inner = inner.clone();
                let c = inner.canvas(self.loaded.base);
                self.screen = Affine2 { a: k, b: 0.0, c: 0.0, d: k, tx: r.min.x, ty: r.min.y };
                self.scene(&inner, c, Affine2::IDENTITY, 1, false);
            }
            Look::Frame(_) | Look::Rendered => return false,
        }
        true
    }

    /// Dessine une scène, `parent` menant de son canevas au canevas principal.
    /// `selectable` : ses éléments peuvent porter la sélection (premier
    /// niveau, ou contenu d'un groupe).
    pub fn scene(&mut self, scene: &Scene, canvas: Canvas, parent: Affine2, depth: usize, selectable: bool) {
        for item in &scene.items {
            if !item.visible {
                continue;
            }
            let Some(src) = self.loaded.source(&item.source_uuid) else { continue };
            // Les sources purement audio n'ont rien à montrer.
            if matches!(
                src.id.as_str(),
                "wasapi_input_capture" | "wasapi_output_capture" | "wasapi_process_output_capture"
            ) {
                continue;
            }
            let src = src.clone();
            self.item(item, &src, canvas, parent, depth, selectable);
        }
    }

    fn hit(&mut self, depth: usize, uuid: &str, quad: [Pos2; 4]) {
        if depth == 0 {
            self.hits.push((uuid.to_owned(), quad));
        }
    }

    fn item(
        &mut self,
        item: &SceneItem,
        src: &Source,
        canvas: Canvas,
        parent: Affine2,
        depth: usize,
        selectable: bool,
    ) {
        let selected = selectable && self.selected == Some(src.uuid.as_str());
        if selected {
            self.selected_parent = Some((parent, canvas));
        }
        match self.look(src) {
            Some(((w, h), look)) if w > 0 && h > 0 => {
                self.sizes.push((src.uuid.clone(), (w, h)));
                if depth == 0 {
                    let (tl, br) = item.item_box(canvas, (w, h));
                    self.boxes.push((src.uuid.clone(), tl, br));
                }
                let t = item.transform(canvas, w, h);
                let draw = t.draw.then(&parent);
                let (cw, ch) = (t.size.0 as f32, t.size.1 as f32);
                let quad = [(0.0, 0.0), (cw, 0.0), (cw, ch), (0.0, ch)].map(|(x, y)| self.to_screen(&draw, x, y));
                match look {
                    Look::Image(_) | Look::Color(_) if !self.content => {}
                    Look::Image(tex) => {
                        let (u0, v0) = (t.crop.left as f32 / w as f32, t.crop.top as f32 / h as f32);
                        let (u1, v1) =
                            ((w - t.crop.right.min(w)) as f32 / w as f32, (h - t.crop.bottom.min(h)) as f32 / h as f32);
                        let uv = [(u0, v0), (u1, v0), (u1, v1), (u0, v1)];
                        let mut mesh = Mesh::with_texture(tex.id());
                        for (p, (u, v)) in quad.iter().zip(uv) {
                            mesh.vertices.push(egui::epaint::Vertex {
                                pos: *p,
                                uv: Pos2::new(u, v),
                                color: Color32::WHITE,
                            });
                        }
                        mesh.add_triangle(0, 1, 2);
                        mesh.add_triangle(0, 2, 3);
                        self.painter.add(Shape::mesh(mesh));
                    }
                    Look::Color(c) => {
                        self.painter.add(Shape::convex_polygon(quad.to_vec(), c, Stroke::NONE));
                    }
                    Look::Scene(name) => {
                        if depth < 8
                            && let Some((_, inner)) = self.loaded.scene_or_group(&name)
                        {
                            let inner = inner.clone();
                            let c = inner.canvas(self.loaded.base);
                            self.scene(&inner, c, draw, depth + 1, selectable && src.is_group());
                        }
                    }
                    Look::Rendered => {}
                    Look::Frame(glyph) => {
                        let fill = Color32::from_rgba_unmultiplied(79, 94, 101, 40);
                        self.painter.add(Shape::convex_polygon(
                            quad.to_vec(),
                            fill,
                            Stroke::new(1.0, Color32::from_rgb(79, 94, 101)),
                        ));
                        self.label(quad, glyph, &item.name);
                    }
                }
                let frame = t.frame.then(&parent);
                let hit = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|(x, y)| self.to_screen(&frame, x, y));
                self.hit(depth, &src.uuid, hit);
                if selected {
                    // `DrawSelectedItem` : un côté rogné (sans cadre) en
                    // tirets de la couleur de rognage.
                    let c = item.crop;
                    let cropped = if item.bounds_type == BoundsType::None {
                        [c.top > 0, c.right > 0, c.bottom > 0, c.left > 0]
                    } else {
                        [false; 4]
                    };
                    self.selection_sides(&frame, cropped);
                    self.selected_frame = Some(frame);
                }
            }
            _ => {
                // Taille inconnue sans rendu : le cadre si l'élément en a un,
                // sinon son point d'ancrage.
                let icon_for = match src.id.as_str() {
                    "game_capture" => icon::GAME_CONTROLLER,
                    "window_capture" => icon::APP_WINDOW,
                    "monitor_capture" => icon::MONITOR,
                    "dshow_input" => icon::VIDEO_CAMERA,
                    "image_source" => icon::IMAGE_BROKEN,
                    _ => icon::QUESTION,
                };
                if item.bounds_type != BoundsType::None {
                    if depth == 0 {
                        let (tl, br) = item.item_box(canvas, (0, 0));
                        self.boxes.push((src.uuid.clone(), tl, br));
                    }
                    let t = item.transform(canvas, 0, 0);
                    let frame = t.frame.then(&parent);
                    let quad =
                        [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|(x, y)| self.to_screen(&frame, x, y));
                    let c = Color32::from_rgb(120, 126, 140);
                    self.painter.add(Shape::convex_polygon(
                        quad.to_vec(),
                        Color32::from_rgba_unmultiplied(120, 126, 140, 18),
                        Stroke::new(1.0, c),
                    ));
                    self.label(quad, icon_for, &item.name);
                    self.hit(depth, &src.uuid, quad);
                    if selected {
                        self.selection(&frame);
                        self.selected_frame = Some(frame);
                    }
                } else {
                    let p = self.to_screen(&parent, item.absolute_pos(canvas).x, item.absolute_pos(canvas).y);
                    let c = if selected { self.accent } else { Color32::from_rgb(150, 156, 170) };
                    self.painter.circle_stroke(p, 5.0, Stroke::new(1.5, c));
                    self.painter
                        .line_segment([p - egui::vec2(9.0, 0.0), p + egui::vec2(9.0, 0.0)], Stroke::new(1.0, c));
                    self.painter
                        .line_segment([p - egui::vec2(0.0, 9.0), p + egui::vec2(0.0, 9.0)], Stroke::new(1.0, c));
                    let text = format!("{icon_for}  {}", item.name);
                    let galley = egui::translate::untranslated(|| {
                        self.painter.layout_no_wrap(text, FontId::proportional(12.0), c)
                    });
                    let mut r = Rect::from_min_size(p + egui::vec2(12.0, 6.0), galley.size() + egui::vec2(10.0, 4.0));
                    while self.labels.iter().any(|l| l.intersects(r)) {
                        r = r.translate(egui::vec2(0.0, r.height() + 2.0));
                    }
                    self.labels.push(r);
                    self.painter.rect_filled(r, 3.0, Color32::from_rgba_unmultiplied(9, 22, 29, 220));
                    self.painter.galley(r.min + egui::vec2(5.0, 2.0), galley, c);
                    // Cible : le repère et son étiquette.
                    let zone = r.union(Rect::from_center_size(p, egui::vec2(20.0, 20.0)));
                    self.hit(
                        depth,
                        &src.uuid,
                        [zone.left_top(), zone.right_top(), zone.right_bottom(), zone.left_bottom()],
                    );
                }
            }
        }
    }

    fn label(&mut self, quad: [Pos2; 4], glyph: &str, name: &str) {
        let r = Rect::from_points(&quad);
        if r.width() < 40.0 || r.height() < 24.0 {
            return;
        }
        let galley = egui::translate::untranslated(|| {
            self.painter.layout_no_wrap(
                format!("{glyph}  {name}"),
                FontId::proportional(13.0),
                Color32::from_rgb(189, 194, 196),
            )
        });
        let mut lr = Rect::from_center_size(r.center(), galley.size() + egui::vec2(12.0, 6.0));
        while self.labels.iter().any(|l| l.intersects(lr)) {
            lr = lr.translate(egui::vec2(0.0, lr.height() + 2.0));
        }
        self.labels.push(lr);
        self.painter.rect_filled(lr, 3.0, Color32::from_rgba_unmultiplied(9, 22, 29, 200));
        self.painter.galley(lr.min + egui::vec2(6.0, 3.0), galley, Color32::WHITE);
    }

    /// Cadre de sélection et ses huit poignées, comme dans l'aperçu d'OBS.
    fn selection(&self, frame: &Affine2) {
        self.selection_sides(frame, [false; 4]);
    }

    /// Cadre de sélection et ses poignées ; `cropped` : haut, droite, bas,
    /// gauche rognés.
    fn selection_sides(&self, frame: &Affine2, cropped: [bool; 4]) {
        let pts = [(0.0, 0.0), (0.5, 0.0), (1.0, 0.0), (1.0, 0.5), (1.0, 1.0), (0.5, 1.0), (0.0, 1.0), (0.0, 0.5)]
            .map(|(x, y)| self.to_screen(frame, x, y));
        let sides = [(pts[0], pts[2]), (pts[2], pts[4]), (pts[4], pts[6]), (pts[6], pts[0])];
        for ((a, b), crop) in sides.into_iter().zip(cropped) {
            if crop {
                self.painter.extend(Shape::dashed_line(&[a, b], Stroke::new(1.5, self.crop_color), 6.0, 4.0));
            } else {
                self.painter.line_segment([a, b], Stroke::new(1.5, self.accent));
            }
        }
        for p in pts {
            self.painter.rect_filled(Rect::from_center_size(p, egui::vec2(7.0, 7.0)), 1.0, self.accent);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::quad_contains;
    use eframe::egui::Pos2;

    #[test]
    fn point_dans_un_quadrilatere() {
        let carre = [Pos2::new(0.0, 0.0), Pos2::new(10.0, 0.0), Pos2::new(10.0, 10.0), Pos2::new(0.0, 10.0)];
        assert!(quad_contains(&carre, Pos2::new(5.0, 5.0)));
        assert!(!quad_contains(&carre, Pos2::new(11.0, 5.0)));
        // Losange (carré tourné de 45°) : le coin du carré englobant est dehors.
        let losange = [Pos2::new(5.0, 0.0), Pos2::new(10.0, 5.0), Pos2::new(5.0, 10.0), Pos2::new(0.0, 5.0)];
        assert!(quad_contains(&losange, Pos2::new(5.0, 5.0)));
        assert!(!quad_contains(&losange, Pos2::new(1.0, 1.0)));
        // Sens inverse : même résultat.
        let mut inverse = losange;
        inverse.reverse();
        assert!(quad_contains(&inverse, Pos2::new(5.0, 5.0)));
    }
}
