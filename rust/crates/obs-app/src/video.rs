//! Rendu des scènes par le moteur vidéo (`obs-video`) : l'arbre de dessin
//! est construit comme `scene_video_render` (éléments visibles dans
//! l'ordre, `render_item` avec ou sans texture intermédiaire), puis rendu
//! sur le GPU de l'interface et affiché dans l'aperçu.

use crate::model::Loaded;
use eframe::egui;
use obs_scene::{Affine2, BlendMethod, BlendType, Canvas, ScaleFilter, Scene, SceneItem, Source};
use obs_video::{Blend, Engine, Layer, Node, TexId, Texture};
use std::collections::HashMap;

/// Une cible : sa texture et son identifiant dans egui.
struct Target {
    tex: Texture,
    egui: Option<egui::TextureId>,
    /// Rendu OpenGL de l'interface : copie relue chaque image.
    handle: Option<egui::TextureHandle>,
}

/// Image décodée d'une source.
struct Img {
    id: TexId,
    size: (u32, u32),
    /// Date du fichier, relue chaque seconde (`image_source_tick`).
    modified: Option<std::time::SystemTime>,
    checked: std::time::Instant,
}

/// Texte rendu par GDI+ : réglages, image, fichier lu.
struct Text {
    params: obs_platform::text::TextParams,
    id: TexId,
    size: (u32, u32),
    /// Lecture depuis un fichier (`read_from_file`) : chemin, date, dernier
    /// contrôle (`TextSource::Tick`).
    file: Option<(String, Option<std::time::SystemTime>, std::time::Instant)>,
    file_text: String,
}

pub struct Video {
    engine: Engine,
    /// `None` : périphérique à part, images relues et envoyées à egui.
    render_state: Option<eframe::egui_wgpu::RenderState>,
    targets: HashMap<String, Target>,
    /// Images par chemin (`None` : illisible).
    images: HashMap<String, Option<Img>>,
    /// Textes par source.
    texts: HashMap<String, Text>,
    next_id: TexId,
}

/// Contenu d'une source : taille et dessins, en pixels de la source.
type Content = ((u32, u32), Vec<Node>);

/// `vec4_from_rgba_srgb` de la couleur d'une source couleur.
fn color_of(src: &Source) -> ((u32, u32), u32) {
    let s = &src.settings;
    // Valeurs par défaut de chaque version (`color-source.c`).
    let (dc, dw, dh) = match src.versioned_id.as_str() {
        "color_source" => (0xFFFF_FFFFu32, 400, 400),
        "color_source_v2" => (0xFFFF_FFFF, 1920, 1080),
        _ => (0xFFD1_D1D1, 1920, 1080),
    };
    let get = |k: &str, d: i64| if s.has_user_value(k) { s.get_int(k) } else { d };
    let size = (get("width", dw as i64).max(0) as u32, get("height", dh as i64).max(0) as u32);
    (size, get("color", dc as i64) as u32)
}

/// Les dessins composés avec `m` (pixels locaux → cible).
fn transformed(nodes: Vec<Node>, m: &Affine2) -> Vec<Node> {
    nodes
        .into_iter()
        .map(|n| match n {
            Node::Solid { xf, width, height, color, blend, srgb } => {
                Node::Solid { xf: xf.then(m), width, height, color, blend, srgb }
            }
            Node::Texture { xf, width, height, tex, blend, srgb, point } => {
                Node::Texture { xf: xf.then(m), width, height, tex, blend, srgb, point }
            }
            Node::Layer(mut l) => {
                l.xf = l.xf.then(m);
                Node::Layer(l)
            }
        })
        .collect()
}

/// `item_texture_enabled`
fn needs_texture(item: &SceneItem, bounds_crop: bool, nested_scene: bool) -> bool {
    !item.crop.is_empty()
        || bounds_crop
        || item.scale_filter != ScaleFilter::Disable
        || item.blend_method == BlendMethod::SrgbOff
        || item.blend_type != BlendType::Normal
        || nested_scene
}

impl Video {
    /// Sur le GPU de l'interface quand elle tourne avec wgpu, sinon sur un
    /// périphérique à part.
    pub fn new(render_state: Option<eframe::egui_wgpu::RenderState>) -> Option<Self> {
        let engine = match &render_state {
            Some(rs) => Engine::new(rs.device.clone(), rs.queue.clone()),
            None => Engine::headless()?,
        };
        Some(Self {
            engine,
            render_state,
            targets: HashMap::new(),
            images: HashMap::new(),
            texts: HashMap::new(),
            next_id: 1,
        })
    }

    /// Image d'une source image, décodée et prémultipliée comme
    /// `gs_image_file4` (`GS_IMAGE_ALPHA_PREMULTIPLY_SRGB`).
    fn image(&mut self, path: &str) -> Option<(TexId, (u32, u32))> {
        let modified = || std::fs::metadata(path).and_then(|m| m.modified()).ok();
        // Fichier modifié : relu, comme OBS qui surveille sa date.
        if let Some(Some(img)) = self.images.get_mut(path)
            && img.checked.elapsed().as_secs_f32() >= 1.0
        {
            img.checked = std::time::Instant::now();
            if modified() != img.modified {
                self.images.remove(path);
            }
        }
        if !self.images.contains_key(path) {
            let img = image::open(path).ok().map(|i| {
                let mut rgba = i.to_rgba8();
                let size = rgba.dimensions();
                obs_video::premultiply_srgb(&mut rgba);
                let id = self.next_id;
                self.next_id += 1;
                self.engine.upload(id, size.0, size.1, &rgba);
                Img { id, size, modified: modified(), checked: std::time::Instant::now() }
            });
            self.images.insert(path.to_owned(), img);
        }
        self.images.get(path)?.as_ref().map(|i| (i.id, i.size))
    }

    /// `TextSource::Update` puis `RenderText` quand les réglages changent.
    fn text(&mut self, src: &Source, base: (u32, u32)) -> Option<(TexId, (u32, u32))> {
        use obs_platform::text::{Align, TextParams, VAlign, main_string, rgb_to_bgr, transform_text};
        let mut s = src.settings.clone();
        crate::props::defaults(&src.versioned_id, base, &mut s);
        let font = s.get_obj("font").cloned().unwrap_or_default();
        let flags = font.get_int("flags");
        let u = |k: &str| s.get_int(k) as u32;
        let chatlog = s.get_bool("chatlog");
        let lines = s.get_int("chatlog_lines") as i32;
        let read_from_file = s.get_bool("read_from_file");
        // Fichier relu quand sa date change (contrôle chaque seconde).
        let entry = self.texts.get_mut(&src.uuid);
        let file_text = if read_from_file {
            let path = s.get_string("file").to_owned();
            let modified = || std::fs::metadata(&path).and_then(|m| m.modified()).ok();
            match entry {
                Some(t) if t.file.as_ref().is_some_and(|(p, _, c)| *p == path && c.elapsed().as_secs_f32() < 1.0) => {
                    t.file_text.clone()
                }
                Some(t) if t.file.as_ref().is_some_and(|(p, m, _)| *p == path && *m == modified()) => {
                    if let Some(f) = t.file.as_mut() {
                        f.2 = std::time::Instant::now();
                    }
                    t.file_text.clone()
                }
                _ => {
                    // `os_quick_read_utf8_file`
                    let raw = std::fs::read(&path).ok().map(|b| {
                        let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).map(<[u8]>::to_vec).unwrap_or(b);
                        String::from_utf8_lossy(&b).into_owned()
                    });
                    let mut text = main_string(raw.as_deref().unwrap_or(""), chatlog, lines).to_owned();
                    if !text.is_empty() && !text.ends_with('\n') {
                        text.push('\n');
                    }
                    if let Some(t) = self.texts.get_mut(&src.uuid) {
                        t.file = Some((path.clone(), modified(), std::time::Instant::now()));
                        t.file_text = text.clone();
                    }
                    text
                }
            }
        } else {
            let mut text = main_string(s.get_string("text"), chatlog, lines).to_owned();
            if !text.is_empty() {
                text.push('\n');
            }
            text
        };
        let gradient = s.get_bool("gradient");
        let (color, opacity) = (rgb_to_bgr(u("color")), u("opacity"));
        let params = TextParams {
            text: transform_text(&file_text, s.get_int("transform")),
            face: font.get_string("face").to_owned(),
            face_size: font.get_int("size") as i32,
            bold: flags & 1 != 0,
            italic: flags & 2 != 0,
            underline: flags & 4 != 0,
            strikeout: flags & 8 != 0,
            color,
            opacity,
            color2: if gradient { rgb_to_bgr(u("gradient_color")) } else { color },
            opacity2: if gradient { u("gradient_opacity") } else { opacity },
            gradient_dir: s.get_double("gradient_dir") as f32,
            bk_color: rgb_to_bgr(u("bk_color")),
            bk_opacity: u("bk_opacity"),
            align: match s.get_string("align") {
                "center" => Align::Center,
                "right" => Align::Right,
                _ => Align::Left,
            },
            valign: match s.get_string("valign") {
                "center" => VAlign::Center,
                "bottom" => VAlign::Bottom,
                _ => VAlign::Top,
            },
            vertical: s.get_bool("vertical"),
            antialiasing: s.get_bool("antialiasing"),
            use_outline: s.get_bool("outline"),
            outline_size: (u("outline_size") as f32).round(),
            outline_color: rgb_to_bgr(u("outline_color")),
            outline_opacity: u("outline_opacity"),
            use_extents: s.get_bool("extents"),
            old_extents: src.versioned_id != "text_gdiplus_v3",
            wrap: s.get_bool("extents_wrap"),
            extents_cx: u("extents_cx"),
            extents_cy: u("extents_cy"),
        };
        if let Some(t) = self.texts.get(&src.uuid)
            && t.params == params
        {
            return Some((t.id, t.size));
        }
        let img = obs_platform::text::render(&params)?;
        // BGRA de GDI+ vers RGBA, alpha non prémultiplié (dessin « Draw »
        // dans l'état de mélange de la scène).
        let mut rgba = img.bgra;
        for px in rgba.as_chunks_mut::<4>().0.iter_mut() {
            px.swap(0, 2);
        }
        let id = match self.texts.get(&src.uuid) {
            Some(t) => t.id,
            None => {
                self.next_id += 1;
                self.next_id - 1
            }
        };
        self.engine.upload(id, img.width, img.height, &rgba);
        let size = (img.width, img.height);
        let (file, file_text_kept) = match self.texts.remove(&src.uuid) {
            Some(t) => (t.file, t.file_text),
            None => (None, String::new()),
        };
        let file = if read_from_file { file } else { None };
        let mut t = Text { params, id, size, file, file_text: file_text_kept };
        if read_from_file && t.file.is_none() {
            let path = s.get_string("file").to_owned();
            let m = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
            t.file = Some((path, m, std::time::Instant::now()));
            t.file_text = file_text;
        }
        self.texts.insert(src.uuid.clone(), t);
        Some((id, size))
    }

    /// Images à relire (fichier changé, propriétés modifiées).
    pub fn forget_images(&mut self) {
        self.texts.clear();
        self.images.clear();
        self.engine.retain_textures(|_| false);
    }

    /// `obs_source_video_render` d'une source : sa taille et ses dessins.
    fn content(&mut self, l: &Loaded, src: &Source, depth: usize) -> Option<Content> {
        match src.id.as_str() {
            "color_source" => {
                let (size, c) = color_of(src);
                let color = obs_video::color_srgb(c);
                Some((
                    size,
                    vec![Node::Solid {
                        xf: Affine2::IDENTITY,
                        width: size.0 as f32,
                        height: size.1 as f32,
                        color,
                        blend: Blend::Straight,
                        srgb: true,
                    }],
                ))
            }
            "image_source" => {
                let (tex, size) = self.image(src.settings.get_string("file"))?;
                Some((
                    size,
                    vec![Node::Texture {
                        xf: Affine2::IDENTITY,
                        width: size.0 as f32,
                        height: size.1 as f32,
                        tex,
                        blend: Blend::Premultiplied,
                        srgb: true,
                        point: false,
                    }],
                ))
            }
            "text_gdiplus" => {
                let (tex, size) = self.text(src, (l.base.width, l.base.height))?;
                Some((
                    size,
                    vec![Node::Texture {
                        xf: Affine2::IDENTITY,
                        width: size.0 as f32,
                        height: size.1 as f32,
                        tex,
                        blend: Blend::Straight,
                        srgb: true,
                        point: false,
                    }],
                ))
            }
            "scene" | "group" if depth < 16 => {
                let (_, scene) = l.scene_or_group(&src.name)?;
                let scene = scene.clone();
                let c = scene.size(l.base);
                let nodes = self.scene_nodes(l, &scene, scene.canvas(l.base), depth + 1);
                Some(((c.width, c.height), nodes))
            }
            _ => None,
        }
    }

    /// `scene_video_render`
    fn scene_nodes(&mut self, l: &Loaded, scene: &Scene, canvas: Canvas, depth: usize) -> Vec<Node> {
        let mut out = Vec::new();
        for item in &scene.items {
            if !item.visible {
                continue;
            }
            let Some(src) = l.source(&item.source_uuid) else { continue };
            let src = src.clone();
            let Some(((w, h), content)) = self.content(l, &src, depth) else { continue };
            if w == 0 || h == 0 {
                continue;
            }
            let t = item.transform(canvas, w, h);
            let nested = src.id == "scene";
            let bounds_crop = t.crop.left != item.crop.left
                || t.crop.top != item.crop.top
                || t.crop.right != item.crop.right
                || t.crop.bottom != item.crop.bottom;
            if needs_texture(item, bounds_crop, nested) {
                // `gs_texrender` de la taille rognée ; la source y est
                // décalée du rognage.
                let shift = Affine2 { tx: -(t.crop.left as f32), ty: -(t.crop.top as f32), ..Affine2::IDENTITY };
                out.push(Node::Layer(Box::new(Layer {
                    xf: t.draw,
                    width: t.size.0,
                    height: t.size.1,
                    children: transformed(content, &shift),
                    scale: item.scale_filter,
                    output_scale: (t.output_scale.x, t.output_scale.y),
                    blend: item.blend_type,
                    srgb: item.blend_method != BlendMethod::SrgbOff,
                })));
            } else {
                out.extend(transformed(content, &t.draw));
            }
        }
        out
    }

    /// Rend la scène `name` dans sa cible ; rend l'identifiant de texture
    /// d'egui à afficher sur le canevas.
    pub fn scene(&mut self, ctx: &egui::Context, l: &Loaded, name: &str) -> Option<egui::TextureId> {
        let (_, scene) = l.scene(name)?;
        let scene = scene.clone();
        let canvas = scene.canvas(l.base);
        let nodes = self.scene_nodes(l, &scene, canvas, 0);
        self.draw(ctx, name, (l.base.width, l.base.height), &nodes)
    }

    /// Une source seule, à sa taille (projecteur de source, aperçu des
    /// propriétés et des filtres).
    pub fn source(&mut self, ctx: &egui::Context, l: &Loaded, src: &Source) -> Option<(egui::TextureId, (u32, u32))> {
        let (size, nodes) = self.content(l, src, 0)?;
        if size.0 == 0 || size.1 == 0 {
            return None;
        }
        let id = self.draw(ctx, &format!("source:{}", src.uuid), size, &nodes)?;
        Some((id, size))
    }

    /// Rend `nodes` dans la cible `key` de taille `size`.
    fn draw(&mut self, ctx: &egui::Context, key: &str, size: (u32, u32), nodes: &[Node]) -> Option<egui::TextureId> {
        let (w, h) = (size.0.max(1), size.1.max(1));
        let resized = self.targets.get(key).is_none_or(|t| t.tex.width != w || t.tex.height != h);
        if resized {
            let tex = self.engine.create_target(w, h);
            let egui = self.render_state.as_ref().map(|rs| {
                rs.renderer.write().register_native_texture(&rs.device, &tex.view, eframe::wgpu::FilterMode::Linear)
            });
            if let Some(old) = self.targets.insert(key.to_owned(), Target { tex, egui, handle: None })
                && let (Some(id), Some(rs)) = (old.egui, &self.render_state)
            {
                rs.renderer.write().free_texture(&id);
            }
        }
        let t = self.targets.get_mut(key)?;
        self.engine.render(&t.tex, nodes);
        if let Some(id) = t.egui {
            return Some(id);
        }
        // Interface en OpenGL : l'image est relue et confiée à egui.
        let rgba = self.engine.read(&t.tex);
        let img = egui::ColorImage::from_rgba_premultiplied([w as usize, h as usize], &rgba);
        match &mut t.handle {
            Some(hd) => hd.set(img, egui::TextureOptions::LINEAR),
            None => t.handle = Some(ctx.load_texture(format!("video-{key}"), img, egui::TextureOptions::LINEAR)),
        }
        t.handle.as_ref().map(|h| h.id())
    }

    /// Oublie les cibles des scènes qui n'existent plus.
    pub fn retain_scenes(&mut self, keep: impl Fn(&str) -> bool) {
        let gone: Vec<String> = self.targets.keys().filter(|k| !keep(k)).cloned().collect();
        for k in gone {
            if let Some(t) = self.targets.remove(&k)
                && let (Some(id), Some(rs)) = (t.egui, &self.render_state)
            {
                rs.renderer.write().free_texture(&id);
            }
        }
    }

    /// Relit le rendu d'une scène (tests).
    #[cfg(test)]
    pub fn read(&self, name: &str) -> Option<(u32, u32, Vec<u8>)> {
        let t = self.targets.get(name)?;
        Some((t.tex.width, t.tex.height, self.engine.read(&t.tex)))
    }
}

/// Dessine une texture de taille `size` ajustée et centrée dans `rect`.
pub fn paint_fit(painter: &egui::Painter, tex: egui::TextureId, size: (u32, u32), rect: egui::Rect) {
    let k = (rect.width() / size.0 as f32).min(rect.height() / size.1 as f32);
    let r = egui::Rect::from_center_size(rect.center(), egui::vec2(size.0 as f32 * k, size.1 as f32 * k));
    painter.image(tex, r, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
}
