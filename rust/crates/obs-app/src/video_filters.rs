//! Filtres vidéo d'obs-filters dans le rendu d'une source : chacun reçoit le
//! rendu de sa cible (la source, ou le filtre précédent dans l'ordre du
//! fichier) et le dessine avec son effet (`obs_source_process_filter_begin`
//! puis `_end`). Réglages traduits comme les `*_update` et `*_tick` d'OBS.

use super::{Alpha, Content, Video};
use crate::model::Loaded;
use obs_data::Data;
use obs_scene::{Affine2, Source};
use obs_video::{Blend, Filter, FilterFx, FxTex, Node, ScaleKind, TexId};
use std::collections::VecDeque;
use std::time::Instant;

/// État d'un filtre entre deux images (par uuid du filtre).
#[derive(Default)]
pub(super) struct FilterState {
    /// Dernière image d'interface où le filtre a été rendu.
    pub(super) seen: u64,
    last: Option<Instant>,
    /// Défilement : décalage en coordonnées de texture.
    offset: [f32; 2],
    lut: Option<LutState>,
    delay: Option<Delay>,
    /// Filtre « User-defined shader » : horloges et aléas du shader.
    shader: Option<crate::shader_filter::State>,
    /// Images de ses paramètres texture : fichier et texture du moteur.
    shader_images: ShaderImages,
    /// `previous_image`, `previous_output` : textures gardées.
    shader_prev: Previous,
    /// Filtre « Freeze » : image figée.
    pub(super) freeze: Option<Frozen>,
    /// Filtre « Composite Blur » : noyau gaussien, temps de l'animation.
    blur: Option<crate::composite_blur::State>,
    /// Filtre « Scale To Sound » : niveau du son écouté.
    sts: Option<crate::scale_to_sound::State>,
    /// Filtre « Time Warp Scan » : temps, position de la ligne, textures.
    tws: Option<crate::time_warp_scan::State>,
    /// Filtre « Recursion Effect » : file d'images, gardée pendant que la
    /// source est cachée (vidée par « Reset Trigger » : `recursion_sync`).
    rec: Option<crate::recursion_effect::State>,
    /// Filtre « Dynamic Delay » : vitesse, décalage, images gardées (tenus
    /// par `dynamic_delay_step`, même source cachée).
    dd: Option<crate::dynamic_delay::State>,
    /// Filtre « Replay Filter » : cible du rendu et relectures en cours.
    replay: Option<ReplayCap>,
    /// Filtres « Contour », « Lueur », « Ombre » : textures de leurs passes.
    passes: Vec<TexId>,
}

/// `gs_texrender` du filtre « Freeze » : l'image figée, sa taille, et
/// `processed_frame` (faux : l'image suivante est capturée de nouveau).
pub(super) struct Frozen {
    tex: TexId,
    size: (u32, u32),
    pub(super) processed: bool,
}

/// `freeze_part.effect` du plugin, compilé une fois.
fn freeze_effect() -> Option<std::sync::Arc<obs_video::effect::Effect>> {
    thread_local! {
        static FX: Option<std::sync::Arc<obs_video::effect::Effect>> = {
            let text = include_str!("../data/freeze-filter/freeze_part.effect");
            match obs_video::effect::create(text, "freeze_part.effect", &|_| None) {
                Ok(e) => Some(std::sync::Arc::new(e)),
                Err(e) => {
                    log::error!("freeze_part.effect : {e}");
                    None
                }
            }
        };
    }
    FX.with(Clone::clone)
}

/// Clé des pipelines de `freeze_part.effect`.
const FREEZE_KEY: u64 = 1 << 54;

/// Paires de textures d'un filtre shader (entrée, sortie), échangées une
/// fois par image d'interface.
#[derive(Default)]
struct Previous {
    frame: u64,
    /// Rang de la texture à lire dans chaque paire.
    read: usize,
    tex: [Option<[TexId; 2]>; 2],
    /// Textures déjà rendues.
    written: [[bool; 2]; 2],
    size: [(u32, u32); 2],
}

/// Images des paramètres texture d'un shader, par paramètre.
type ShaderImages = std::collections::HashMap<String, ShaderImage>;

/// `param->image` : fichier, texture du moteur (`None` : illisible), GIF
/// animé.
struct ShaderImage {
    path: String,
    tex: Option<(TexId, (u32, u32))>,
    anim: Option<super::Anim>,
}

/// Transition « User-defined shader » : horloges du shader et images de
/// ses paramètres, par réglages (`shader_filter::settings_key`).
#[derive(Default)]
pub(super) struct ShaderTransition {
    /// Dernière image d'interface où elle a été rendue.
    pub(super) seen: u64,
    last: Option<Instant>,
    state: crate::shader_filter::State,
    images: ShaderImages,
}

impl ShaderTransition {
    /// Textures que l'état détient.
    pub(super) fn textures(&self) -> Vec<TexId> {
        self.images.values().filter_map(|i| i.tex.map(|t| t.0)).collect()
    }
}

impl Video {
    /// `shader_transition_video_render` au temps `t`, à la taille `size` ;
    /// `depth` : profondeur du rendu (sources lues par le shader).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn shader_transition_nodes(
        &mut self,
        l: &Loaded,
        settings: &Data,
        t: f32,
        size: (u32, u32),
        a: Option<Vec<Node>>,
        b: Option<Vec<Node>>,
        depth: usize,
    ) -> Vec<Node> {
        let mut s = settings.clone();
        crate::shader_filter::transition_defaults(&mut s);
        let key = crate::shader_filter::settings_key(&s);
        let mut st = self.shader_transitions.remove(&key).unwrap_or_default();
        let now = Instant::now();
        let dt = st.last.map_or(0.0, |p| now.duration_since(p).as_secs_f32());
        st.last = Some(now);
        st.seen = self.frame;
        let mut images = std::mem::take(&mut st.images);
        let mut inputs = ShaderInputs { v: self, l, images: &mut images, refs: Vec::new(), prev: None, parent: None };
        let nodes = crate::shader_filter::render_transition(&mut st.state, &s, size, dt, t, a, b, &mut inputs);
        let refs = inputs.refs;
        st.images = images;
        self.shader_transitions.insert(key, st);
        let refs: Vec<Vec<Node>> = refs
            .iter()
            .map(|u| match l.source(u).cloned() {
                Some(src) if depth < 16 => self.content(l, &src, depth + 1).map(|c| c.1).unwrap_or_default(),
                _ => Vec::new(),
            })
            .collect();
        resolve_script(nodes, &[], (0, 0), &refs)
    }
}

/// Images et sources que lit un filtre shader.
struct ShaderInputs<'a> {
    v: &'a mut Video,
    l: &'a Loaded,
    images: &'a mut ShaderImages,
    /// Sources lues (`SOURCE_REF` + rang).
    refs: Vec<String>,
    /// Textures gardées (filtre seulement).
    prev: Option<&'a mut Previous>,
    /// Source du filtre (`obs_filter_get_parent`) ; aucune pour une
    /// transition.
    parent: Option<&'a str>,
}

impl ShaderInputs<'_> {
    /// Source rendue à sa taille (filtres compris) sur fond transparent
    /// (`obs_source_get_width`, `obs_source_video_render`).
    fn rendered(&mut self, name: &str) -> Option<FxTex> {
        use crate::scripting_lua::gfx::SOURCE_REF;
        let (k, base) = crate::shader_filter::Inputs::source(self, name)?;
        let size = self.v.sizes.get(&self.refs[k]).copied().unwrap_or(base);
        let node = Node::Texture {
            xf: Affine2::IDENTITY,
            width: 0.0,
            height: 0.0,
            tex: SOURCE_REF + k as TexId,
            blend: Blend::Straight,
            srgb: true,
            point: false,
        };
        Some(FxTex::Nodes { width: size.0, height: size.1, nodes: vec![node] })
    }
}

impl crate::shader_filter::Inputs for ShaderInputs<'_> {
    /// `gs_image_file_init` (`GS_IMAGE_ALPHA_PREMULTIPLY_SRGB`), relu quand
    /// le fichier du paramètre change.
    fn image(&mut self, param: &str, path: &str) -> Option<(TexId, (u32, u32))> {
        let now = Instant::now();
        if let Some(img) = self.images.get_mut(param)
            && img.path == path
        {
            // `gs_image_file_tick` puis `gs_image_file_update_texture`.
            if let (Some((id, size)), Some(a)) = (img.tex, img.anim.as_mut()) {
                if let Some(last) = a.last
                    && a.tick(now.duration_since(last).as_nanos() as u64)
                {
                    self.v.engine.upload(id, size.0, size.1, a.current());
                }
                a.last = Some(now);
            }
            return img.tex;
        }
        if let Some(ShaderImage { tex: Some((old, _)), .. }) = self.images.remove(param) {
            self.v.engine.retain_textures(|id| id != old);
        }
        let (tex, anim) = match super::decode_image(path, Alpha::PremultiplySrgb) {
            Some(((w, h), rgba, anim)) => {
                let id = self.v.next_id;
                self.v.next_id += 1;
                self.v.engine.upload(id, w, h, &rgba);
                (Some((id, (w, h))), anim)
            }
            None => (None, None),
        };
        let anim = anim.map(|mut a| {
            a.last = Some(now);
            a
        });
        self.images.insert(param.to_owned(), ShaderImage { path: path.to_owned(), tex, anim });
        tex
    }

    /// `obs_get_source_by_name`, taille de base à la dernière image.
    fn source(&mut self, name: &str) -> Option<(usize, (u32, u32))> {
        let l = self.l;
        let src = l.sources.iter().find(|s| s.name == name)?;
        // Source encore jamais dessinée (affichée nulle part) : rendue une
        // fois pour connaître sa taille.
        if self.v.base_size(&src.uuid).is_none() && !self.v.probing.contains(&src.uuid) {
            self.v.probing.push(src.uuid.clone());
            let _ = self.v.content(l, src, 1);
            self.v.probing.pop();
        }
        let size = self.v.base_size(&src.uuid).filter(|s| s.0 != 0 && s.1 != 0)?;
        let k = match self.refs.iter().position(|r| *r == src.uuid) {
            Some(k) => k,
            None => {
                self.refs.push(src.uuid.clone());
                self.refs.len() - 1
            }
        };
        Some((k, size))
    }

    /// `obs_get_source_by_name` puis la source du filtre, chacune gardée
    /// si elle a du son (`OBS_SOURCE_AUDIO`).
    fn audio(&mut self, name: &str) -> Option<obs_audio::Levels> {
        use crate::props_filters::{AUDIO, source_flags};
        let audible = |s: &&Source| source_flags(&s.id) & AUDIO != 0;
        let named = (!name.is_empty())
            .then(|| self.l.globals.iter().map(|(_, g)| g).chain(self.l.sources.iter()).find(|s| s.name == name))
            .flatten()
            .filter(audible);
        let src = match named {
            Some(s) => s,
            None => self.parent.and_then(|p| self.l.source(p)).filter(audible)?,
        };
        crate::audio::latest_levels(&src.uuid)
    }

    fn previous(&mut self, which: usize, size: (u32, u32)) -> Option<(Option<TexId>, TexId)> {
        let p = self.prev.as_deref_mut()?;
        // Nouvelle taille : `create_or_reset_texrender`, rien à relire.
        if p.size[which] != size {
            p.size[which] = size;
            p.written[which] = [false, false];
        }
        let pair = *p.tex[which].get_or_insert_with(|| {
            self.v.next_id += 2;
            [self.v.next_id - 2, self.v.next_id - 1]
        });
        let (r, w) = (p.read, 1 - p.read);
        p.written[which][w] = true;
        Some((p.written[which][r].then_some(pair[r]), pair[w]))
    }
}

impl FilterState {
    /// Textures que l'état détient.
    pub(super) fn textures(&self) -> Vec<TexId> {
        let mut out = Vec::new();
        if let Some(Some((id, _))) = self.lut.as_ref().map(|l| l.loaded.as_ref()) {
            out.push(*id);
        }
        if let Some(d) = &self.delay {
            out.extend(d.frames.iter().map(|f| f.0));
        }
        out.extend(self.shader_images.values().filter_map(|i| i.tex.map(|t| t.0)));
        out.extend(self.shader_prev.tex.iter().flatten().flatten());
        out.extend(self.freeze.as_ref().map(|f| f.tex));
        out.extend(self.blur.as_ref().and_then(|b| b.scratch));
        out.extend(&self.passes);
        out.extend(self.tws.as_ref().map(|t| t.textures()).unwrap_or_default());
        out.extend(self.rec.as_ref().map(|r| r.textures()).unwrap_or_default());
        out.extend(self.dd.as_ref().map(|d| d.textures()).unwrap_or_default());
        out
    }

    /// File de Recursion Effect : gardée quand le filtre n'est pas rendu.
    pub(super) fn keeps_frames(&self) -> bool {
        self.rec.is_some() || self.dd.is_some() || self.replay.is_some()
    }
}

/// `replay_filter_offscreen_render` : la cible rendue une fois par image
/// vidéo (`gs_texrender`), relue sans attendre le GPU (`gs_stage_texture`)
/// ; l'image arrive dans les tampons du filtre quand la copie est faite.
#[derive(Default)]
pub(super) struct ReplayCap {
    target: Option<obs_video::Texture>,
    next: Option<Instant>,
    /// Relectures lancées : heure de l'image, taille.
    pending: std::collections::VecDeque<(u64, (u32, u32), obs_video::Readback)>,
    /// Image d'interface du dernier rendu forcé ([`Video::replay_poll`]).
    forced: u64,
}

/// LUT chargée par `color_grade_filter_update`.
struct LutState {
    /// Fichier, quantité, alpha conservé : un changement relit la LUT.
    key: (String, u64, bool),
    loaded: Option<(TexId, FilterFx)>,
}

/// `gpu_delay` : images gardées, la plus ancienne devant.
struct Delay {
    delay_ms: i64,
    size: (u32, u32),
    interval_ns: u64,
    frames: VecDeque<(TexId, bool)>,
    next: Option<Instant>,
}

/// `vec4_from_rgba` : couleur `0xAABBGGRR` telle quelle.
pub(super) fn rgba(c: u32) -> [f32; 4] {
    [0, 8, 16, 24].map(|s| ((c >> s) & 0xFF) as f32 / 255.0)
}

/// `%d` de `sscanf` : blancs, signe, chiffres ; le reste de la chaîne.
fn scan_int(s: &str) -> Option<(i32, &str)> {
    let t = s.trim_start();
    let (neg, t) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let n = t.bytes().take_while(u8::is_ascii_digit).count();
    if n == 0 {
        return None;
    }
    let v = t[..n].bytes().fold(0i64, |a, d| a.saturating_mul(10).saturating_add(i64::from(d - b'0')));
    let v = if neg { -v } else { v };
    Some((v as i32, &t[n..]))
}

/// `sscanf(s, "%d<sep>%d")` = 2.
pub(super) fn scan_pair(s: &str, sep: char) -> Option<(i32, i32)> {
    let (a, r) = scan_int(s)?;
    let (b, _) = scan_int(r.strip_prefix(sep)?)?;
    Some((a, b))
}

/// `%f` de `sscanf` : blancs puis le plus long préfixe décimal ; le reste.
fn scan_float(s: &str) -> Option<(f32, &str)> {
    let t = s.trim_start();
    let b = t.as_bytes();
    let mut i = 0;
    if matches!(b.first(), Some(b'+' | b'-')) {
        i = 1;
    }
    let lower = t[i..].to_ascii_lowercase();
    for word in ["infinity", "inf", "nan"] {
        if lower.starts_with(word) {
            let v: f32 = if word == "nan" { f32::NAN } else { f32::INFINITY };
            let v = if b.first() == Some(&b'-') { -v } else { v };
            return Some((v, &t[i + word.len()..]));
        }
    }
    let digits = |from: usize| b[from..].iter().take_while(|c| c.is_ascii_digit()).count();
    let int = digits(i);
    let mut end = i + int;
    let mut frac = 0;
    if b.get(end) == Some(&b'.') {
        frac = digits(end + 1);
        end += 1 + frac;
    }
    if int == 0 && frac == 0 {
        return None;
    }
    if matches!(b.get(end), Some(b'e' | b'E')) {
        let mut j = end + 1;
        if matches!(b.get(j), Some(b'+' | b'-')) {
            j += 1;
        }
        let e = digits(j);
        if e > 0 {
            end = j + e;
        }
    }
    let text = t[..end].trim_end_matches('.');
    let v: f32 = if text.ends_with(['+', '-']) || text.is_empty() { 0.0 } else { text.parse().ok()? };
    Some((v, &t[end..]))
}

/// `sscanf(line, "%f %f %f")` = 3.
fn scan3(s: &str) -> Option<[f32; 3]> {
    let (a, r) = scan_float(s)?;
    let (b, r) = scan_float(r)?;
    let (c, _) = scan_float(r)?;
    Some([a, b, c])
}

/// `sscanf(line, "<word> %f %f %f")` = 3 (le blanc du format accepte zéro
/// blanc ou plus).
fn scan_word3(s: &str, word: &str) -> Option<[f32; 3]> {
    scan3(s.strip_prefix(word)?)
}

/// `sscanf(line, "<word> %u")` = 1.
fn scan_word_u(s: &str, word: &str) -> Option<u32> {
    scan_int(s.strip_prefix(word)?).map(|(v, _)| v as u32)
}

/// `half_from_float` de libobs (d'après `XMConvertFloatToHalf`).
pub(super) fn half_from_float(f: f32) -> u16 {
    let mut v = f.to_bits();
    let sign = (v & 0x8000_0000) >> 16;
    v &= 0x7FFF_FFFF;
    let r = if v > 0x477F_E000 {
        if (v & 0x7F80_0000) == 0x7F80_0000 && (v & 0x7F_FFFF) != 0 { 0x7FFF } else { 0x7C00 }
    } else if v == 0 {
        0
    } else {
        if v < 0x3880_0000 {
            let shift = 113u32.wrapping_sub(v >> 23);
            v = (0x80_0000 | (v & 0x7F_FFFF)).wrapping_shr(shift);
        } else {
            v = v.wrapping_add(0xC800_0000);
        }
        (v.wrapping_add(0x0FFF).wrapping_add((v >> 13) & 1) >> 13) & 0x7FFF
    };
    (r | sign) as u16
}

/// `gs_srgb_nonlinear_to_linear`
fn srgb_to_linear(u: f32) -> f32 {
    if u <= 0.04045 { u / 12.92 } else { ((u + 0.055) / 1.055).powf(2.4) }
}

/// Fichier .cube lu par `load_cube_file`.
#[derive(Debug, PartialEq)]
pub(super) struct Cube {
    pub width: u32,
    pub is_3d: bool,
    /// RGBA en demi-flottants, valeurs linéarisées.
    pub data: Vec<u16>,
    pub min: [f32; 3],
    pub max: [f32; 3],
}

/// Plus grande LUT acceptée (la carte graphique refuse au-delà).
const MAX_CUBE_3D: u32 = 256;
const MAX_CUBE_1D: u32 = 16384;

/// `load_cube_file` : métadonnées jusqu'à la première ligne de trois
/// nombres, puis `width` (1D) ou `width³` (3D) entrées.
pub(super) fn parse_cube(text: &[u8]) -> Option<Cube> {
    // `fgets` par lignes de 255 caractères au plus.
    let mut lines = Vec::new();
    for raw in text.split_inclusive(|&b| b == b'\n') {
        for chunk in raw.chunks(255) {
            lines.push(String::from_utf8_lossy(chunk).into_owned());
        }
    }
    let mut it = lines.iter();
    let (mut min, mut max) = ([0.0f32; 3], [1.0f32; 3]);
    let (mut w1, mut w3) = (0u32, 0u32);
    let mut first = None;
    for line in it.by_ref() {
        if let Some(v) = scan3(line) {
            first = Some(v);
            break;
        } else if let Some(v) = scan_word3(line, "DOMAIN_MIN") {
            min = v;
        } else if let Some(v) = scan_word3(line, "DOMAIN_MAX") {
            max = v;
        } else if let Some(u) = scan_word_u(line, "LUT_1D_SIZE") {
            w1 = u;
        } else if let Some(u) = scan_word_u(line, "LUT_3D_SIZE") {
            w3 = u;
        }
    }
    if min[0] >= max[0] || min[1] >= max[1] || min[2] >= max[2] {
        log::warn!(
            "Invalid CUBE LUT domain: [{:.6}, {:.6}], [{:.6}, {:.6}], [{:.6}, {:.6}]",
            min[0],
            max[0],
            min[1],
            max[1],
            min[2],
            max[2]
        );
        return None;
    }
    let mut entry = first?;
    let (width, is_3d) = if w1 > 0 {
        (w1, false)
    } else if w3 > 0 {
        (w3, true)
    } else {
        return None;
    };
    if width > if is_3d { MAX_CUBE_3D } else { MAX_CUBE_1D } {
        return None;
    }
    let count = if is_3d { width as usize * width as usize * width as usize } else { width as usize };
    let mut data = Vec::with_capacity(count * 4);
    for n in 0..count {
        data.extend(entry.map(|c| half_from_float(srgb_to_linear(c))));
        data.push(0x3C00);
        if n + 1 < count {
            // `get_cube_entry` : la prochaine ligne de trois nombres.
            entry = it.by_ref().find_map(|l| scan3(l))?;
        }
    }
    Some(Cube { width, is_3d, data, min, max })
}

/// `make_clut_texture_png` : image 512 × 512 (ou de même aire) en cube 64³.
pub(super) fn clut_from_png(w: u32, h: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    const LUT: u32 = 64;
    if !w.is_multiple_of(LUT) || !h.is_multiple_of(LUT) || w * h != LUT * LUT * LUT {
        return None;
    }
    let (mw, mh) = (w / LUT, h / LUT);
    let mut out = Vec::with_capacity((LUT * LUT * LUT * 4) as usize);
    for z in 0..LUT {
        let zx = (z % mw) * LUT;
        let zy = (z / mh) * LUT;
        for y in 0..LUT {
            let row = w * (zy + y);
            for x in 0..LUT {
                let i = ((row + zx + x) * 4) as usize;
                out.extend_from_slice(rgba.get(i..i + 4)?);
            }
        }
    }
    Some(out)
}

/// Matrice 4 × 4 d'OBS (lignes x, y, z, t).
type Mat = [[f32; 4]; 4];

const IDENTITY: Mat = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

/// `matrix4_mul`
fn mat_mul(a: &Mat, b: &Mat) -> Mat {
    let mut o = [[0.0; 4]; 4];
    for (r, row) in o.iter_mut().enumerate() {
        for (c, v) in row.iter_mut().enumerate() {
            *v = (a[r][0] * b[0][c] + a[r][1] * b[1][c]) + (a[r][2] * b[2][c] + a[r][3] * b[3][c]);
        }
    }
    o
}

/// Saturation (poids 0,299, 0,587, 0,114) et teinte + opacité
/// (`color_correction_filter_update_*`).
fn sat_hue(s: &Data, opacity: f32) -> (Mat, Mat) {
    let saturation = s.get_double("saturation") as f32 + 1.0;
    let (rw, gw, bw) = (0.299f32, 0.587f32, 0.114f32);
    let (omr, omg, omb) = ((1.0 - saturation) * rw, (1.0 - saturation) * gw, (1.0 - saturation) * bw);
    let sat = [
        [omr + saturation, omr, omr, 0.0],
        [omg, omg + saturation, omg, 0.0],
        [omb, omb, omb + saturation, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let hue_shift = s.get_double("hue_shift") as f32;
    let half_angle = 0.5f32 * (f64::from(hue_shift) / (180.0 / std::f64::consts::PI)) as f32;
    let root3 = 0.57735f32;
    let q = root3 * (f64::from(half_angle)).sin() as f32;
    let qw = (f64::from(half_angle)).cos() as f32;
    let cross = q * q;
    let square = q * q * 2.0;
    let wimag = q * qw;
    let diag = 0.5 - square;
    let a_line = cross + wimag;
    let b_line = cross - wimag;
    let hue = [
        [diag * 2.0, b_line * 2.0, a_line * 2.0, 0.0],
        [a_line * 2.0, diag * 2.0, b_line * 2.0, 0.0],
        [b_line * 2.0, a_line * 2.0, diag * 2.0, 0.0],
        [0.0, 0.0, 0.0, opacity],
    ];
    (sat, hue)
}

/// Gamma d'OBS : négatif → −g + 1, sinon 1 / (g + 1).
fn gamma_of(g: f64) -> f32 {
    (if g < 0.0 { -g + 1.0 } else { 1.0 / (g + 1.0) }) as f32
}

/// `color_correction_filter_update_v1`
pub(super) fn color_matrix_v1(s: &Data) -> (f32, Mat) {
    let gamma = gamma_of(s.get_double("gamma"));
    let contrast = s.get_double("contrast") as f32 + 1.0;
    let omc = (1.0 - contrast) / 2.0;
    let con = [[contrast, 0.0, 0.0, 0.0], [0.0, contrast, 0.0, 0.0], [0.0, 0.0, contrast, 0.0], [omc, omc, omc, 1.0]];
    let b = s.get_double("brightness") as f32;
    let mut bright = IDENTITY;
    bright[3] = [b, b, b, 1.0];
    let opacity = s.get_int("opacity") as f32 * 0.01;
    let (sat, hue) = sat_hue(s, opacity);
    let c = rgba(s.get_int("color") as u32);
    let mut color = IDENTITY;
    color[0][0] = c[0];
    color[1][1] = c[1];
    color[2][2] = c[2];
    color[3] = [c[3] * c[0], c[3] * c[1], c[3] * c[2], 1.0];
    let m = mat_mul(&bright, &con);
    let m = mat_mul(&m, &sat);
    let m = mat_mul(&m, &hue);
    (gamma, mat_mul(&m, &color))
}

/// `color_correction_filter_update_v2`
pub(super) fn color_matrix_v2(s: &Data) -> (f32, Mat) {
    let gamma = gamma_of(s.get_double("gamma"));
    let c = s.get_double("contrast") as f32;
    let contrast = if c < 0.0 { 1.0 / (-c + 1.0) } else { c + 1.0 };
    let mut con = IDENTITY;
    con[0][0] = contrast;
    con[1][1] = contrast;
    con[2][2] = contrast;
    let b = s.get_double("brightness") as f32;
    let mut bright = IDENTITY;
    bright[3] = [b, b, b, 1.0];
    let (sat, hue) = sat_hue(s, s.get_double("opacity") as f32);
    let mul = obs_video::color_srgb(s.get_int("color_multiply") as u32);
    let add = obs_video::color_srgb(s.get_int("color_add") as u32);
    let mut color = IDENTITY;
    color[0][0] = mul[0];
    color[1][1] = mul[1];
    color[2][2] = mul[2];
    color[3] = [add[0], add[1], add[2], 1.0];
    let m = mat_mul(&con, &bright);
    let m = mat_mul(&m, &sat);
    let m = mat_mul(&m, &hue);
    (gamma, mat_mul(&m, &color))
}

/// Couleur clé des incrustations (`key_color_type` l'emporte).
fn key_color(s: &Data, chroma: bool) -> u32 {
    let c = s.get_int("key_color") as u32;
    match s.get_string("key_color_type") {
        "green" => 0x00FF00,
        "blue" if chroma => 0xFF9900,
        "blue" => 0xFF0000,
        "red" if !chroma => 0x0000FF,
        "magenta" => 0xFF00FF,
        _ => c,
    }
}

/// Contraste, luminosité, gamma et couleur (opacité) des incrustations.
fn key_color_settings(s: &Data, v1: bool) -> ([f32; 4], f32, f32, f32, f32) {
    let c = s.get_double("contrast");
    let contrast = (if c < 0.0 { 1.0 / (-c + 1.0) } else { c + 1.0 }) as f32;
    let gamma = gamma_of(s.get_double("gamma"));
    if v1 {
        let opacity = s.get_int("opacity") as u32;
        let color = 0x00FF_FFFF | (opacity.wrapping_mul(255) / 100).wrapping_shl(24);
        (rgba(color), 1.0, contrast, (s.get_double("brightness") * 0.5) as f32, gamma)
    } else {
        ([1.0; 4], s.get_double("opacity") as f32, contrast, s.get_double("brightness") as f32, gamma)
    }
}

/// `scale_filter_update` puis `_tick` : taille de sortie et effet, ou rien
/// (`obs_source_skip_video_filter`).
pub(super) fn scale_plan(s: &Data, base: (u32, u32), target: (u32, u32)) -> Option<((u32, u32), FilterFx)> {
    let res = s.get_string("resolution");
    let sampling = s.get_string("sampling");
    let (cx_in, cy_in, aspect_only) = if res == "Résolution de base (canevas)" {
        (base.0 as i32, base.1 as i32, false)
    } else if let Some((a, b)) = scan_pair(res, 'x') {
        (a, b, false)
    } else {
        let (a, b) = scan_pair(res, ':')?;
        (a, b, true)
    };
    let (cx, cy) = (target.0 as i32, target.1 as i32);
    if cx == 0 || cy == 0 {
        return None;
    }
    let (cx_f, cy_f) = (f64::from(cx), f64::from(cy));
    let old_aspect = cx_f / cy_f;
    let new_aspect = f64::from(cx_in) / f64::from(cy_in);
    let (mut cx_out, mut cy_out) = (cx, cy);
    if aspect_only {
        if (old_aspect - new_aspect).abs() <= 1e-4 {
            return None;
        } else if new_aspect > old_aspect {
            cx_out = (cy_f * new_aspect) as i32;
        } else {
            cy_out = (cx_f / new_aspect) as i32;
        }
    } else {
        cx_out = cx_in;
        cy_out = cy_in;
    }
    let point = sampling.eq_ignore_ascii_case("point");
    let lower_than_2x = cx_out < cx / 2 || cy_out < cy / 2;
    let can_undistort = s.get_bool("undistort");
    let (kind, undistort) = if lower_than_2x && !point {
        (ScaleKind::Lowres, false)
    } else if point {
        (ScaleKind::Point, false)
    } else if sampling.eq_ignore_ascii_case("bilinear") {
        (ScaleKind::Bilinear, false)
    } else if sampling.eq_ignore_ascii_case("lanczos") {
        (ScaleKind::Lanczos, can_undistort)
    } else if sampling.eq_ignore_ascii_case("area") {
        (if cx_out >= cx && cy_out >= cy { ScaleKind::AreaUpscale } else { ScaleKind::Area }, false)
    } else {
        (ScaleKind::Bicubic, can_undistort)
    };
    let undistort = undistort.then(|| (new_aspect / old_aspect) as f32);
    Some(((cx_out.max(0) as u32, cy_out.max(0) as u32), FilterFx::Scale { kind, undistort }))
}

/// Masque d'image gardant ses proportions : `mul_val`, `add_val`.
pub(super) fn mask_fit(source: (u32, u32), mask: (u32, u32)) -> ([f32; 2], [f32; 2]) {
    let (sx, sy) = (source.0 as f32, source.1 as f32);
    let (mut mx, mut my) = (mask.0 as f32, mask.1 as f32);
    let size_to_x = sx / sy < mx / my;
    let fix = if size_to_x { sx / mx } else { sy / my };
    mx *= fix;
    my *= fix;
    let mul = [sx / mx, sy / my];
    let add = [-(sx * 0.5 - mx * 0.5) / mx, -(sy * 0.5 - my * 0.5) / my];
    (mul, add)
}

/// Espace de couleur d'un rendu (`gs_color_space`), canevas SDR.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Space {
    /// `GS_CS_SRGB` : texture 8 bits.
    Srgb,
    /// `GS_CS_SRGB_16F`
    Srgb16f,
    /// `GS_CS_709_EXTENDED` : linéaire, au-delà de 1.
    Extended,
}

/// Ce qu'un filtre prévu dessine.
enum Draw {
    Fx {
        fx: FilterFx,
        /// `OBS_SOURCE_SRGB`
        srgb: bool,
        premul: bool,
        /// Rognage, défilement, mise à l'échelle : `DrawTonemap` quand
        /// l'espace étendu est dessiné dans une cible sRGB.
        tonemap: bool,
    },
    Delay {
        uuid: String,
        delay_ms: i64,
        tick: bool,
    },
    /// Filtre écrit en Lua ou filtre shader : ses dessins de cette image,
    /// précédés des textures gardées à rendre.
    Script(String, Vec<Node>, Vec<crate::shader_filter::Capture>),
    /// Filtre « Freeze » : l'image figée, et le masque (gauche, droite,
    /// haut, bas, de 0 à 1) qui laisse voir la cible ailleurs.
    Freeze {
        uuid: String,
        mask: Option<[f32; 4]>,
    },
    /// Filtre « Replay Filter » : la cible capturée, puis laissée passer.
    ReplayCapture {
        uuid: String,
    },
    /// Filtre « Dynamic Delay » : image d'interface où le temps avance.
    DynamicDelay {
        uuid: String,
        tick: bool,
    },
    /// Filtre « Recursion Effect » : réglages, image d'interface où le
    /// temps avance.
    Recursion {
        uuid: String,
        params: crate::recursion_effect::Params,
        tick: bool,
    },
    /// Filtre « Time Warp Scan » : réglages et image de fond.
    TimeWarp {
        uuid: String,
        params: crate::time_warp_scan::Params,
        image: Option<TexId>,
    },
}

/// Un filtre de la chaîne, avant que ses cibles soient connues.
struct Step {
    in_size: (u32, u32),
    /// Espace de la texture où sa cible est rendue
    /// (`obs_source_process_filter_begin_with_color_space`).
    layer: Space,
    in_space: Space,
    draw: Option<Draw>,
}

/// Dessins d'un script où sa cible de filtre remplace `FILTER_INPUT`
/// (texture d'un effet, ou cible dessinée telle quelle :
/// `obs_source_skip_video_filter`) et le rendu de chaque source qu'il
/// dessine remplace `SOURCE_REF` (`obs_source_video_render`).
pub(super) fn resolve_script(nodes: Vec<Node>, input: &[Node], size: (u32, u32), refs: &[Vec<Node>]) -> Vec<Node> {
    use crate::scripting_lua::gfx::{FILTER_INPUT, SOURCE_REF};
    let fix = |t: &mut FxTex| match t {
        FxTex::Tex(id) if *id == FILTER_INPUT => {
            *t = FxTex::Nodes { width: size.0, height: size.1, nodes: input.to_vec() };
        }
        FxTex::Nodes { nodes, .. } => *nodes = resolve_script(std::mem::take(nodes), input, size, refs),
        FxTex::Tex(_) => {}
    };
    let mut out = Vec::with_capacity(nodes.len());
    for n in nodes {
        match n {
            Node::Texture { xf, width, height, tex, .. } if tex == FILTER_INPUT => {
                let s =
                    Affine2 { a: width / size.0.max(1) as f32, d: height / size.1.max(1) as f32, ..Affine2::IDENTITY };
                out.extend(super::transformed(input.to_vec(), &s.then(&xf)));
            }
            Node::Texture { xf, tex, .. } if (SOURCE_REF..SOURCE_REF + refs.len() as TexId).contains(&tex) => {
                out.extend(super::transformed(refs[(tex - SOURCE_REF) as usize].clone(), &xf));
            }
            Node::Effect(mut e) => {
                for t in &mut e.textures {
                    fix(&mut t.1);
                }
                out.push(Node::Effect(e));
            }
            Node::Layer(mut l) => {
                l.children = resolve_script(std::mem::take(&mut l.children), input, size, refs);
                out.push(Node::Layer(l));
            }
            other => out.push(other),
        }
    }
    out
}

/// Cible de rendu de `Filter` : sa cible, son effet, sa sortie.
fn filter_node(input: Vec<Node>, step: &Step, out: (u32, u32), fx: FilterFx, flags: (bool, bool, bool)) -> Node {
    let (srgb, premul, tonemap) = flags;
    Node::Filter(Box::new(Filter {
        xf: Affine2::IDENTITY,
        width: out.0,
        height: out.1,
        in_width: step.in_size.0,
        in_height: step.in_size.1,
        input,
        fx,
        srgb,
        premultiplied: premul,
        hdr_in: step.layer != Space::Srgb,
        tonemap,
    }))
}

impl Video {
    /// Filtres vidéo actifs de `src`, dans l'ordre du fichier : chacun est
    /// prévu (taille, espace, effet), puis dessiné dans la cible que lui
    /// donne le filtre suivant.
    pub(super) fn apply_filters(&mut self, l: &Loaded, src: &Source, c: Content, depth: usize) -> Content {
        use crate::props_filters::{ASYNC, VIDEO};
        let (mut size, mut nodes) = c;
        let mut space = Space::Srgb;
        let mut steps = Vec::new();
        for f in &src.filters {
            // « Replay Filter » capture même désactivé (rappel de rendu
            // principal du module) ; il laisse passer l'image dans tous les
            // cas.
            if !f.enabled && f.id != crate::replay_source::FILTER_ID {
                continue;
            }
            // Filtre d'un type de script : ses dessins, sa taille
            // (`get_width`, `get_height`) ; sans image encore, il passe.
            if let Some(t) = crate::scripting_lua::gfx::script_type(&f.id) {
                if t.kind != 1 || t.flags & VIDEO == 0 || t.flags & ASYNC != 0 {
                    continue;
                }
                self.filter_inputs.insert(f.uuid.clone(), size);
                let frame = self.script_filter_frames.get(&f.uuid).cloned();
                let draw = frame.as_ref().map(|(_, n)| Draw::Script(f.uuid.clone(), n.clone(), Vec::new()));
                let out = frame.map_or(size, |(s, _)| s);
                self.filter_outputs.insert(f.uuid.clone(), out);
                steps.push((Step { in_size: size, layer: space, in_space: space, draw }, out));
                size = out;
                space = Space::Srgb;
                continue;
            }
            let Some(info) = crate::props_filters::info(&f.versioned_id) else { continue };
            if info.flags & VIDEO == 0 || info.flags & ASYNC != 0 {
                continue;
            }
            let (step, out_size, out_space) = self.plan(l, &src.uuid, f, size, space);
            self.filter_outputs.insert(f.uuid.clone(), out_size);
            steps.push((step, out_size));
            size = out_size;
            space = out_space;
        }
        for k in 0..steps.len() {
            // Cible du filtre : la texture du prochain filtre qui dessine,
            // sinon l'élément de scène (sRGB).
            let current = steps[k + 1..].iter().find(|(s, _)| s.draw.is_some()).map_or(Space::Srgb, |(s, _)| s.layer);
            let (step, out_size) = &steps[k];
            let Some(draw) = &step.draw else { continue };
            nodes = match draw {
                Draw::Fx { fx, srgb, premul, tonemap } => {
                    let tonemap = *tonemap && step.in_space == Space::Extended && current != Space::Extended;
                    vec![filter_node(nodes, step, *out_size, fx.clone(), (*srgb, *premul, tonemap))]
                }
                Draw::Delay { uuid, delay_ms, tick } => self.gpu_delay(uuid, *delay_ms, *tick, step, nodes, current),
                Draw::Freeze { uuid, mask } => self.freeze(uuid, *mask, step, nodes),
                Draw::TimeWarp { uuid, params, image } => self.time_warp(uuid, params, *image, step, nodes),
                Draw::Recursion { uuid, params, tick } => self.recursion(uuid, params, *tick, step, nodes),
                Draw::DynamicDelay { uuid, tick } => self.dynamic_delay(uuid, *tick, step, nodes),
                Draw::ReplayCapture { uuid } => self.replay_capture(uuid, step, nodes),
                Draw::Script(uuid, out, captures) => {
                    let refs = self.render_refs(l, uuid, depth);
                    for (id, size, c, depth) in captures {
                        let c = resolve_script(c.clone(), &nodes, step.in_size, &refs);
                        self.engine.render_to_texture_depth(*id, size.0, size.1, *depth, &c);
                    }
                    resolve_script(out.clone(), &nodes, step.in_size, &refs)
                }
            };
        }
        (size, nodes)
    }

    /// `*_update` et `*_tick` d'un filtre : sa taille, son espace et ce
    /// qu'il dessine (rien : `obs_source_skip_video_filter`).
    fn plan(
        &mut self,
        l: &Loaded,
        parent: &str,
        f: &Source,
        size: (u32, u32),
        space: Space,
    ) -> (Step, (u32, u32), Space) {
        let (w, h) = size;
        let mut step = Step { in_size: size, layer: space, in_space: space, draw: None };
        if w == 0 || h == 0 {
            return (step, size, space);
        }
        let mut s = f.settings.clone();
        crate::props_filters::defaults(&f.versioned_id, &mut s);
        let now = Instant::now();
        let frame = self.frame;
        let mut st = self.filter_states.remove(&f.uuid).unwrap_or_default();
        // Pas rendu à l'image précédente : la source vient d'être affichée.
        let shown = st.seen + 1 < frame;
        let tick = st.seen != frame;
        let dt = if tick && !shown { st.last.map_or(0.0, |t| now.duration_since(t).as_secs_f32()) } else { 0.0 };
        if tick {
            st.seen = frame;
            st.last = Some(now);
        }
        let v = f.versioned_id.as_str();
        let v1 = !v.ends_with("_v2");
        let extended = space == Space::Extended;
        let fx = |fx: FilterFx, srgb: bool, premul: bool| Some(Draw::Fx { fx, srgb, premul, tonemap: false });
        // (effet, taille de sortie, espace rapporté)
        let (draw, out, out_space) = match v {
            "crop_filter" => {
                let geti = |k: &str| s.get_int(k) as i32;
                let (left, top, right, bottom) = (geti("left"), geti("top"), geti("right"), geti("bottom"));
                let (cw, ch) = if s.get_bool("relative") {
                    (w as i32 - left - right, h as i32 - top - bottom)
                } else {
                    (geti("cx"), geti("cy"))
                };
                let (cw, ch) = (cw.max(1), ch.max(1));
                let mul = [cw as f32 / w as f32, ch as f32 / h as f32];
                let add = [left as f32 / w as f32, top as f32 / h as f32];
                let d = Draw::Fx {
                    fx: FilterFx::Crop { mul, add, repeat: false },
                    srgb: true,
                    premul: true,
                    tonemap: true,
                };
                (Some(d), (cw as u32, ch as u32), space)
            }
            "scroll_filter" => {
                let speed = [s.get_double("speed_x") as f32, s.get_double("speed_y") as f32];
                let looped = s.get_bool("loop");
                if shown {
                    st.offset = [0.0; 2];
                }
                for ((o, sp), dim) in st.offset.iter_mut().zip(speed).zip([w, h]) {
                    if sp == 0.0 {
                        *o = 0.0;
                    }
                    *o += 1.0 / dim as f32 * sp * dt;
                    if *o > 1.0 {
                        *o = if looped { *o - 1.0 } else { 1.0 };
                    }
                }
                let cx = if s.get_bool("limit_cx") { s.get_int("cx") as u32 } else { w };
                let cy = if s.get_bool("limit_cy") { s.get_int("cy") as u32 } else { h };
                let mul = [cx as f32 / w as f32, cy as f32 / h as f32];
                let fx = FilterFx::Crop { mul, add: st.offset, repeat: looped };
                (Some(Draw::Fx { fx, srgb: true, premul: true, tonemap: true }), (cx, cy), space)
            }
            "scale_filter" => match scale_plan(&s, (l.base.width, l.base.height), size) {
                Some((o, fx)) => (Some(Draw::Fx { fx, srgb: true, premul: true, tonemap: true }), o, space),
                None => (None, size, space),
            },
            // v1 : `obs_source_process_filter_begin(GS_RGBA)`, sans espace.
            "color_filter" => {
                step.layer = Space::Srgb;
                let (gamma, matrix) = color_matrix_v1(&s);
                (fx(FilterFx::ColorMatrix { gamma, matrix }, false, true), size, Space::Srgb)
            }
            "color_filter_v2" if !extended => {
                let (gamma, matrix) = color_matrix_v2(&s);
                (fx(FilterFx::ColorMatrix { gamma, matrix }, true, true), size, space)
            }
            "color_key_filter" | "color_key_filter_v2" if v1 || !extended => {
                if v1 {
                    step.layer = Space::Srgb;
                }
                let (color, opacity, contrast, brightness, gamma) = key_color_settings(&s, v1);
                let key = rgba(key_color(&s, false) | 0xFF00_0000);
                let k = FilterFx::ColorKey {
                    v1,
                    color,
                    opacity,
                    contrast,
                    brightness,
                    gamma,
                    key,
                    similarity: s.get_int("similarity") as f32 / 1000.0,
                    smoothness: s.get_int("smoothness") as f32 / 1000.0,
                };
                (fx(k, !v1, !v1), size, if v1 { Space::Srgb } else { space })
            }
            "chroma_key_filter" | "chroma_key_filter_v2" if v1 || !extended => {
                if v1 {
                    step.layer = Space::Srgb;
                }
                let (color, opacity, contrast, brightness, gamma) = key_color_settings(&s, v1);
                let k = rgba(key_color(&s, true) | 0xFF00_0000);
                let cb = [-0.100644f32, -0.338572, 0.439216, 0.501961];
                let cr = [0.439216f32, -0.398942, -0.040274, 0.501961];
                let dot = |v: [f32; 4]| (k[0] * v[0] + k[1] * v[1]) + (k[2] * v[2] + k[3] * v[3]);
                let c = FilterFx::ChromaKey {
                    v1,
                    color,
                    opacity,
                    contrast,
                    brightness,
                    gamma,
                    chroma: [dot(cb), dot(cr)],
                    pixel_size: [1.0 / w as f32, 1.0 / h as f32],
                    similarity: s.get_int("similarity") as f32 / 1000.0,
                    smoothness: s.get_int("smoothness") as f32 / 1000.0,
                    spill: s.get_int("spill") as f32 / 1000.0,
                };
                (fx(c, !v1, !v1), size, if v1 { Space::Srgb } else { space })
            }
            "luma_key_filter" | "luma_key_filter_v2" if !extended => {
                let k = FilterFx::LumaKey {
                    v1,
                    max: s.get_double("luma_max") as f32,
                    min: s.get_double("luma_min") as f32,
                    max_smooth: s.get_double("luma_max_smooth") as f32,
                    min_smooth: s.get_double("luma_min_smooth") as f32,
                };
                (fx(k, !v1, !v1), size, if v1 { Space::Srgb } else { space })
            }
            "sharpness_filter" | "sharpness_filter_v2" if !extended => {
                let k = FilterFx::Sharpen {
                    sharpness: s.get_double("sharpness") as f32,
                    width: w as f32,
                    height: h as f32,
                };
                (fx(k, !v1, true), size, if v1 { Space::Srgb } else { space })
            }
            "mask_filter" | "mask_filter_v2" if !extended => {
                let mode = match s.get_string("type") {
                    "mask_alpha_filter.effect" => Some(0),
                    "mask_color_filter.effect" => Some(1),
                    "blend_add_filter.effect" => Some(2),
                    "blend_mul_filter.effect" => Some(3),
                    "blend_sub_filter.effect" => Some(4),
                    _ => None,
                };
                let path = s.get_string("image_path").to_owned();
                let key = format!("{}\u{0}masque", f.uuid);
                let image = match (mode, path.is_empty()) {
                    (Some(_), false) => self.image_file(&key, &path, Alpha::Straight, false),
                    _ => None,
                };
                let draw = match (mode, image) {
                    (Some(mode), Some((image, isz))) if isz.0 > 0 && isz.1 > 0 => {
                        let c = s.get_int("color") as u32;
                        let mut color = if v1 { rgba(c) } else { obs_video::color_srgb(c) };
                        color[3] = if v1 {
                            (s.get_int("opacity") as f64 * 0.01) as f32
                        } else {
                            s.get_double("opacity") as f32
                        };
                        let (mul, add) =
                            if s.get_bool("stretch") { ([1.0, 1.0], [0.0, 0.0]) } else { mask_fit(size, isz) };
                        fx(FilterFx::Mask { image, mode, color, mul, add }, !v1, true)
                    }
                    _ => None,
                };
                (draw, size, if v1 { Space::Srgb } else { space })
            }
            "clut_filter" if !extended => (self.lut(&mut st, &s).and_then(|k| fx(k, true, true)), size, space),
            "sdr_on_hdr_filter" => {
                let draw = (!extended).then(|| {
                    let k = FilterFx::SdrOnHdr {
                        multiplier: s.get_int("sdr_white_level_nits") as f32 / self.sdr_white,
                        power: s.get_double("power") as f32,
                        // `gamma == GAMMA_SRGB` (1) : GammaSrgb, sinon GammaPower.
                        gamma_power: s.get_int("gamma") != 1,
                    };
                    Draw::Fx { fx: k, srgb: true, premul: true, tonemap: false }
                });
                (draw, size, Space::Extended)
            }
            "hdr_tonemap_filter" => {
                let transform = s.get_int("transform");
                let nits = |k: &str| s.get_int(k) as f32;
                let draw = extended.then(|| {
                    let multiplier =
                        self.sdr_white * if transform == 0 { 1.0 / nits("sdr_white_level_nits") } else { 0.0001 };
                    let (input_nits, output_nits) = if transform == 2 {
                        (nits("sdr_input_maximum_nits"), nits("sdr_output_maximum_nits"))
                    } else {
                        (nits("hdr_input_maximum_nits"), nits("hdr_output_maximum_nits"))
                    };
                    let k = FilterFx::HdrTonemap {
                        mode: transform.clamp(0, 2) as u32,
                        multiplier,
                        input_nits,
                        output_nits,
                    };
                    Draw::Fx { fx: k, srgb: true, premul: true, tonemap: false }
                });
                // `hdr_tonemap_filter_get_color_space`, demandé par le filtre
                // suivant (sRGB puis sRGB 16 bits proposés).
                let sdr = transform == 0 || transform == 2;
                let out_space = if sdr && space != Space::Srgb16f { Space::Srgb16f } else { space };
                (draw, size, out_space)
            }
            "gpu_delay" => {
                let delay_ms = s.get_int("delay_ms");
                let n = delay_ms.max(0) as u64 * 1_000_000 / self.interval_ns().max(1);
                if n == 0 {
                    (None, size, Space::Srgb)
                } else {
                    (Some(Draw::Delay { uuid: f.uuid.clone(), delay_ms, tick }), size, space)
                }
            }
            // `freeze_update` : masque en pourcentages.
            crate::freeze_filter::ID => {
                let mask = s.get_bool("mask").then(|| {
                    ["mask_left", "mask_right", "mask_top", "mask_bottom"].map(|k| s.get_double(k) as f32 / 100.0)
                });
                (Some(Draw::Freeze { uuid: f.uuid.clone(), mask }), size, Space::Srgb)
            }
            // `composite_blur_video_tick`, `_render` : passes dessinées
            // comme le dessin d'un filtre de script.
            crate::composite_blur::ID => {
                use crate::composite_blur as cb;
                let mut blur = st.blur.take().unwrap_or_default();
                let c = cb::Settings::of(&s);
                if tick {
                    blur.tick(&c, dt);
                }
                let mut images = std::mem::take(&mut st.shader_images);
                let mut prev = std::mem::take(&mut st.shader_prev);
                if prev.frame != self.frame {
                    prev.frame = self.frame;
                    prev.read = 1 - prev.read;
                }
                // `gs_texture_create_from_file` : image du masque sans
                // prémultiplication.
                let mask_image = (c.mask_type == cb::MASK_IMAGE && !c.mask_image.is_empty())
                    .then(|| self.image_file(&format!("{}\u{0}flou", f.uuid), &c.mask_image, Alpha::Straight, false))
                    .flatten()
                    .map(|(t, _)| FxTex::Tex(t));
                let mut inputs = ShaderInputs {
                    v: self,
                    l,
                    images: &mut images,
                    refs: Vec::new(),
                    prev: Some(&mut prev),
                    parent: Some(parent),
                };
                // Source rendue à sa taille sur fond transparent.
                let mut source = |name: &str| -> Option<FxTex> {
                    use crate::scripting_lua::gfx::SOURCE_REF;
                    if name.is_empty() {
                        return None;
                    }
                    let (k, size) = crate::shader_filter::Inputs::source(&mut inputs, name)?;
                    let node = Node::Texture {
                        xf: Affine2::IDENTITY,
                        width: 0.0,
                        height: 0.0,
                        tex: SOURCE_REF + k as TexId,
                        blend: Blend::Straight,
                        srgb: true,
                        point: false,
                    };
                    Some(FxTex::Nodes { width: size.0, height: size.1, nodes: vec![node] })
                };
                let background = source(&c.background);
                let mask = match c.mask_type {
                    cb::MASK_SOURCE => source(&c.mask_source),
                    cb::MASK_IMAGE => mask_image,
                    _ => None,
                };
                let vector = (c.algo == cb::ALGO_GAUSSIAN && c.kind == cb::TYPE_VECTOR)
                    .then(|| source(&c.vector_source))
                    .flatten();
                let input = crate::shader_filter::Inputs::previous(&mut inputs, 0, size).map(|p| p.1);
                let temporal = (c.algo == cb::ALGO_TEMPORAL)
                    .then(|| crate::shader_filter::Inputs::previous(&mut inputs, 1, size))
                    .flatten();
                let refs = inputs.refs;
                let scratch = *blur.scratch.get_or_insert_with(|| {
                    self.next_id += 1;
                    self.next_id - 1
                });
                let io = |input| cb::Io { input, background, mask, vector, temporal, scratch: Some(scratch) };
                let r = input.and_then(|input| cb::render(&mut blur, &s, size, &io(input)));
                st.blur = Some(blur);
                st.shader_images = images;
                st.shader_prev = prev;
                self.script_refs.insert(f.uuid.clone(), refs);
                match r {
                    Some(r) => (Some(Draw::Script(f.uuid.clone(), r.nodes, r.captures)), r.size, Space::Srgb),
                    None => (None, size, space),
                }
            }
            // `effect_3d_video_render` : la cible projetée en 3D.
            crate::effect_3d::ID => {
                let p = crate::effect_3d::Params::read(&s);
                self.script_refs.insert(f.uuid.clone(), Vec::new());
                let nodes = crate::effect_3d::render(&p, size);
                (Some(Draw::Script(f.uuid.clone(), nodes, Vec::new())), size, Space::Srgb)
            }
            // `dynamic_delay_video_render` (la vitesse avance dans
            // `dynamic_delay_tick`).
            crate::dynamic_delay::ID => (Some(Draw::DynamicDelay { uuid: f.uuid.clone(), tick }), size, Space::Srgb),
            // `replay_filter_offscreen_render` puis `replay_filter_video_render`
            // (`obs_source_skip_video_filter`).
            crate::replay_source::FILTER_ID => (Some(Draw::ReplayCapture { uuid: f.uuid.clone() }), size, space),
            // `dir_watch_media_source_render` : l'image telle quelle (le
            // travail est dans `dir_watch_tick`).
            crate::dir_watch_media::ID => (None, size, space),
            // `recursion_effect_tick`, `_video_render` : une image par
            // image vidéo.
            crate::recursion_effect::ID => {
                let params = crate::recursion_effect::Params::read(&s);
                (Some(Draw::Recursion { uuid: f.uuid.clone(), params, tick }), size, Space::Srgb)
            }
            // `tws_tick` : temps écoulé depuis l'activation ; le rendu
            // (`tws_video_render`) suit, une fois par image.
            crate::time_warp_scan::ID => {
                let params = crate::time_warp_scan::Params::read(&s);
                // `gs_texture_create_from_file` : alpha droit.
                let image = (!params.image.is_empty())
                    .then(|| self.image_file(&format!("{}\u{0}tws", f.uuid), &params.image, Alpha::Straight, false))
                    .flatten()
                    .map(|(t, _)| t);
                let tws = st.tws.get_or_insert_with(Default::default);
                if tick {
                    tws.duration += f64::from(dt);
                    tws.processed = false;
                }
                (Some(Draw::TimeWarp { uuid: f.uuid.clone(), params, image }), size, Space::Srgb)
            }
            // `scale_to_sound_render` : la cible à la taille donnée par le son.
            crate::scale_to_sound::ID => {
                use crate::scale_to_sound as sts;
                let p = sts::Params::read(&s);
                let state = st.sts.get_or_insert_with(Default::default);
                state.update(&p);
                let (aw, ah, show, pos) = {
                    let mut lv = state.level.lock().unwrap_or_else(|e| e.into_inner());
                    sts::frame(&p, &mut lv, size, Instant::now())
                };
                self.script_refs.insert(f.uuid.clone(), Vec::new());
                (Some(Draw::Script(f.uuid.clone(), sts::render(aw, ah, show, pos), Vec::new())), size, Space::Srgb)
            }
            // `stroke_filter_video_render`, `glow_filter_video_render`.
            id if crate::stroke_glow::filter(id).is_some() => {
                use crate::stroke_glow as sg;
                let kind = sg::filter(id).unwrap_or(sg::Kind::Stroke);
                let mut images = ShaderImages::new();
                let mut inputs = ShaderInputs {
                    v: self,
                    l,
                    images: &mut images,
                    refs: Vec::new(),
                    prev: None,
                    parent: Some(parent),
                };
                let fill = sg::fill_name(kind, &s).and_then(|n| inputs.rendered(n));
                let refs = inputs.refs;
                let image = FxTex::Tex(crate::scripting_lua::gfx::FILTER_INPUT);
                let input = sg::Input { filter: true, image, size, fill };
                let kept = sg::Kept { ids: &mut st.passes, next: &mut self.next_id };
                let r = sg::render(kind, &s, &input, kept);
                self.script_refs.insert(f.uuid.clone(), refs);
                (Some(Draw::Script(f.uuid.clone(), r.nodes, r.captures)), r.size, Space::Srgb)
            }
            // `shader_filter_tick`, `_render` : trois passes dessinées
            // comme le dessin d'un filtre de script.
            "shader_filter" => {
                let mut images = std::mem::take(&mut st.shader_images);
                let mut shader = st.shader.take().unwrap_or_default();
                let mut prev = std::mem::take(&mut st.shader_prev);
                // Une image de plus : les textures de chaque paire échangent
                // leur rôle.
                if prev.frame != self.frame {
                    prev.frame = self.frame;
                    prev.read = 1 - prev.read;
                }
                let mut inputs = ShaderInputs {
                    v: self,
                    l,
                    images: &mut images,
                    refs: Vec::new(),
                    prev: Some(&mut prev),
                    parent: Some(parent),
                };
                let r = crate::shader_filter::render(&mut shader, &s, size, dt, shown, &mut inputs);
                let refs = inputs.refs;
                st.shader = Some(shader);
                st.shader_images = images;
                st.shader_prev = prev;
                self.script_refs.insert(f.uuid.clone(), refs);
                match r {
                    Some(r) => (Some(Draw::Script(f.uuid.clone(), r.nodes, r.captures)), r.size, Space::Srgb),
                    None => (None, size, space),
                }
            }
            // Filtres v2 sur l'espace étendu, filtres d'autres modules.
            _ => (None, size, if is_v1_filter(v) { Space::Srgb } else { space }),
        };
        self.filter_states.insert(f.uuid.clone(), st);
        step.draw = draw;
        (step, out, out_space)
    }

    /// Intervalle d'une image vidéo, en nanosecondes.
    fn interval_ns(&self) -> u64 {
        let (num, den) = (u64::from(self.fps.0.max(1)), u64::from(self.fps.1.max(1)));
        ((u128::from(den) * 1_000_000_000) / u128::from(num)) as u64
    }

    /// `color_grade_filter_update` : LUT relue quand le fichier, la
    /// quantité ou « Conserver l'alpha » changent.
    fn lut(&mut self, st: &mut FilterState, s: &Data) -> Option<FilterFx> {
        let path = s.get_string("image_path").to_owned();
        let amount = s.get_double("clut_amount");
        let passthrough = s.get_bool("passthrough_alpha");
        let key = (path.clone(), amount.to_bits(), passthrough);
        if st.lut.as_ref().is_none_or(|l| l.key != key) {
            if let Some(Some((old, _))) = st.lut.take().map(|l| l.loaded) {
                self.engine.retain_textures(|id| id != old);
            }
            let loaded = if path.is_empty() { None } else { self.load_lut(&path, amount as f32, passthrough) };
            st.lut = Some(LutState { key, loaded });
        }
        st.lut.as_ref()?.loaded.as_ref().map(|(_, fx)| fx.clone())
    }

    fn load_lut(&mut self, path: &str, amount: f32, passthrough: bool) -> Option<(TexId, FilterFx)> {
        let id = self.next_id;
        let cube = std::path::Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("cube"));
        let (min, max, scale, offset, is_3d) = if cube {
            let c = parse_cube(&std::fs::read(path).ok()?)?;
            self.next_id += 1;
            self.engine.upload_lut_f16(id, c.width, c.is_3d, &c.data);
            let wm1 = (c.width - 1) as f32;
            let width = c.width as f32;
            let mut scale = [0.0; 3];
            let mut offset = [0.0; 3];
            for i in 0..3 {
                let s = wm1 / (c.max[i] - c.min[i]);
                scale[i] = s / width;
                offset[i] = (-c.min[i] * s + 0.5) / width;
            }
            (c.min, c.max, scale, offset, c.is_3d)
        } else {
            let img = image::open(path).ok()?.to_rgba8();
            let (w, h) = img.dimensions();
            let data = clut_from_png(w, h, img.as_raw())?;
            self.next_id += 1;
            self.engine.upload_lut_srgb8(id, 64, &data);
            let width_i = 1.0f32 / 64.0;
            ([0.0; 3], [1.0; 3], [1.0 - width_i; 3], [0.5 * width_i; 3], true)
        };
        let fx = if !is_3d {
            FilterFx::Lut1d { lut: id, amount, scale, offset, min, max }
        } else {
            let domain = min.iter().any(|&v| v > 0.0) || max.iter().any(|&v| v < 1.0);
            let mode = if domain {
                3
            } else if amount < 1.0 {
                2
            } else if !passthrough {
                1
            } else {
                0
            };
            FilterFx::Lut3d { lut: id, mode, amount, scale, offset, min, max }
        };
        Some((id, fx))
    }

    /// `freeze_video_render` : la cible capturée une fois (de nouveau après
    /// un rafraîchissement, une désactivation ou un changement de taille),
    /// puis `draw_frame` : l'image figée par `freeze_part.effect` ; avec un
    /// masque, la cible d'abord (`obs_source_skip_video_filter`).
    fn freeze(&mut self, uuid: &str, mask: Option<[f32; 4]>, step: &Step, input: Vec<Node>) -> Vec<Node> {
        let size = step.in_size;
        let Some(mut st) = self.filter_states.remove(uuid) else { return input };
        if st.freeze.as_ref().is_some_and(|f| f.size != size)
            && let Some(f) = st.freeze.take()
        {
            self.engine.retain_textures(|id| id != f.tex);
        }
        let fz = st.freeze.get_or_insert_with(|| {
            self.next_id += 1;
            Frozen { tex: self.next_id - 1, size, processed: false }
        });
        if !fz.processed {
            // `gs_texrender_begin` : GS_RGBA vidé, mélange ONE / ZERO.
            self.engine.render_to_texture(fz.tex, size.0, size.1, false, &input);
            fz.processed = true;
        }
        let tex = fz.tex;
        self.filter_states.insert(uuid.to_owned(), st);
        let mut out = if mask.is_some() { input } else { Vec::new() };
        let Some(effect) = freeze_effect() else {
            out.push(Node::Texture {
                xf: Affine2::IDENTITY,
                width: size.0 as f32,
                height: size.1 as f32,
                tex,
                blend: Blend::Premultiplied,
                srgb: false,
                point: false,
            });
            return out;
        };
        let [l, r, t, b] = mask.unwrap_or([1.0; 4]);
        let values = [("maskLeft", l), ("maskRight", r), ("maskTop", t), ("maskBottom", b)]
            .map(|(k, v)| (k.to_owned(), v.to_le_bytes().to_vec()));
        let Some(ti) = effect.techniques.iter().position(|t| t.name == "Draw") else { return out };
        for pass in 0..effect.techniques[ti].passes.len() {
            out.push(Node::Effect(Box::new(obs_video::EffectNode {
                effect: effect.clone(),
                key: FREEZE_KEY,
                technique: ti,
                pass,
                values: values.to_vec(),
                textures: vec![("image".to_owned(), FxTex::Tex(tex), false)],
                xf: Affine2::IDENTITY,
                width: size.0 as f32,
                height: size.1 as f32,
                flip: 0,
                // SRCALPHA / INVSRCALPHA du module sur une capture en alpha
                // droit : ONE / INVSRCALPHA sur la capture prémultipliée.
                blend: Blend::Funcs { enabled: true, src_c: 1, dst_c: 5, src_a: 1, dst_a: 5, op: 0 },
                srgb: false,
                view_proj: None,
            })));
        }
        out
    }

    /// `tws_video_render` : bandes et balayage rendus une fois par image,
    /// puis `draw_frame` (la cible dessinée d'abord si le balayage est
    /// transparent : `obs_source_skip_video_filter`).
    fn time_warp(
        &mut self,
        uuid: &str,
        p: &crate::time_warp_scan::Params,
        image: Option<TexId>,
        step: &Step,
        input: Vec<Node>,
    ) -> Vec<Node> {
        use crate::time_warp_scan as tw;
        let size = step.in_size;
        let Some(mut st) = self.filter_states.remove(uuid) else { return input };
        let mut tws = st.tws.take().unwrap_or_default();
        let mut out = if p.transparent { input.clone() } else { Vec::new() };
        if !tws.processed {
            tws.processed = true;
            // `duration * 1000 > scan_duration` : balayage fini.
            let done = tws.duration * 1000.0 > p.scan_duration as f64;
            if !done {
                let scan = tw::calc_scan(size.0, size.1, p.rotation, p.line_width);
                let a = tw::advance(&scan, tws.duration, p.scan_duration, tws.line_position);
                let (mut bg, mut line) = (None, None);
                if a.width > 0 {
                    if let Some(img) = image {
                        let (band, nodes) = tw::background(&scan, &a, p, img, size);
                        let id = self.band_texture(&mut tws, 0, band);
                        self.engine.render_to_texture(id, band.0, band.1, false, &nodes);
                        bg = Some(id);
                    }
                    let (band, nodes) = tw::line(&scan, &a, p, input, size);
                    let id = self.band_texture(&mut tws, 1, band);
                    self.engine.render_to_texture(id, band.0, band.1, false, &nodes);
                    line = Some((id, band));
                }
                let nodes = tw::scan(&scan, &a, p, bg, line, size);
                let id = *tws.scan.get_or_insert_with(|| {
                    self.next_id += 1;
                    self.next_id - 1
                });
                // Vidé seulement au départ de la ligne.
                if tws.line_position <= 0.0 {
                    self.engine.render_to_texture(id, size.0, size.1, false, &nodes);
                } else {
                    self.engine.render_onto(id, size.0, size.1, &nodes);
                }
                tws.line_position = a.new_position;
            }
        }
        if let Some(tex) = tws.scan {
            out.push(Node::Texture {
                xf: Affine2::IDENTITY,
                width: size.0 as f32,
                height: size.1 as f32,
                tex,
                blend: Blend::Premultiplied,
                srgb: false,
                point: false,
            });
        }
        st.tws = Some(tws);
        self.filter_states.insert(uuid.to_owned(), st);
        out
    }

    /// `recursion_effect_video_render` : à chaque image vidéo, la plus
    /// ancienne image de la file redessinée avec la cible dans `render`,
    /// qui passe en tête ; `draw_frame` : la plus récente, en ONE /
    /// INVSRCALPHA.
    fn recursion(
        &mut self,
        uuid: &str,
        p: &crate::recursion_effect::Params,
        tick: bool,
        step: &Step,
        input: Vec<Node>,
    ) -> Vec<Node> {
        use crate::recursion_effect as re;
        let size = step.in_size;
        let interval_ns = self.interval_ns();
        let now = Instant::now();
        let Some(mut st) = self.filter_states.remove(uuid) else { return input };
        let mut r = st.rec.take().unwrap_or_default();
        let mut freed = Vec::new();
        // `check_size` : nouvelle taille, file refaite (`reset_textures`).
        if r.size != size {
            freed.extend(r.textures());
            r = re::State { size, ..Default::default() };
        }
        // `update_interval` : file allongée à la fin, raccourcie au début.
        if r.interval_ns != interval_ns || r.delay_ns != p.delay_ns {
            r.interval_ns = interval_ns;
            r.delay_ns = p.delay_ns;
            let n = re::frame_count(p.delay_ns, interval_ns);
            while r.frames.len() > n {
                freed.extend(r.frames.pop_front().map(|f| f.0));
            }
            while r.frames.len() < n {
                self.next_id += 1;
                r.frames.push_back((self.next_id - 1, false));
            }
        }
        if !freed.is_empty() {
            self.engine.retain_textures(|id| !freed.contains(&id));
        }
        let due = tick && r.next.is_none_or(|t| now >= t);
        if due && let Some((front, rendered)) = r.frames.pop_front() {
            let interval = std::time::Duration::from_nanos(interval_ns);
            r.next = Some(match r.next {
                Some(t) if now.duration_since(t) < interval => t + interval,
                _ => now + interval,
            });
            let id = *r.render.get_or_insert_with(|| {
                self.next_id += 1;
                self.next_id - 1
            });
            let nodes = re::render(p, size, rendered.then_some(front), input);
            self.engine.render_to_texture(id, size.0, size.1, false, &nodes);
            r.render = Some(front);
            r.frames.push_back((id, true));
        }
        let back = r.frames.back().copied();
        st.rec = Some(r);
        self.filter_states.insert(uuid.to_owned(), st);
        let Some((tex, true)) = back else { return Vec::new() };
        vec![Node::Texture {
            xf: Affine2::IDENTITY,
            width: size.0 as f32,
            height: size.1 as f32,
            tex,
            blend: Blend::Premultiplied,
            srgb: false,
            point: false,
        }]
    }

    /// `dynamic_delay_update` et `dynamic_delay_tick` du filtre `uuid` :
    /// tampon vidé quand la durée baisse ou que le filtre est désactivé ;
    /// vitesse, vitesse visée et décalage à écrire dans la source de texte
    /// (rien quand le filtre reste désactivé).
    pub(crate) fn dynamic_delay_step(
        &mut self,
        uuid: &str,
        enabled: bool,
        p: &crate::dynamic_delay::Params,
        dt: f32,
        ts: u64,
    ) -> Option<(f64, f64, f64)> {
        let st = self.filter_states.entry(uuid.to_owned()).or_default();
        let d = st.dd.get_or_insert_with(Default::default);
        let mut freed = Vec::new();
        if p.duration < d.max_duration {
            freed.extend(d.frames.drain(..).map(|f| f.0));
        }
        d.max_duration = p.duration;
        let out = if enabled != d.enabled {
            d.enabled = enabled;
            if !enabled {
                freed.extend(d.frames.drain(..).map(|f| f.0));
                d.time_diff = 0.0;
                d.speed = 1.0;
                Some((d.speed, d.target_speed, d.time_diff))
            } else {
                d.tick(p, dt, ts);
                Some((d.speed, d.target_speed, d.time_diff))
            }
        } else if enabled {
            d.tick(p, dt, ts);
            Some((d.speed, d.target_speed, d.time_diff))
        } else {
            None
        };
        if !freed.is_empty() {
            self.engine.retain_textures(|id| !freed.contains(&id));
        }
        out
    }

    /// Raccourci d'un filtre « Dynamic Delay » (`index` dans
    /// `dynamic_delay::HOTKEYS`).
    pub(crate) fn dynamic_delay_hotkey(&mut self, uuid: &str, p: &crate::dynamic_delay::Params, index: usize) {
        if let Some(d) = self.filter_states.get_mut(uuid).and_then(|s| s.dd.as_mut()) {
            d.hotkey(p, index);
        }
    }

    /// Tampons de Dynamic Delay des filtres retirés libérés.
    pub(crate) fn dynamic_delay_sync(&mut self, keep: &std::collections::HashSet<String>) {
        let mut freed = Vec::new();
        for (k, s) in self.filter_states.iter_mut() {
            if !keep.contains(k)
                && let Some(d) = s.dd.take()
            {
                freed.extend(d.textures());
            }
        }
        if !freed.is_empty() {
            self.engine.retain_textures(|id| !freed.contains(&id));
        }
    }

    /// `dynamic_delay_video_render` : à chaque image vidéo, la cible
    /// gardée (texture la plus ancienne réutilisée quand elle a fait son
    /// temps) ; `draw_frame` : l'image d'il y a « décalage ».
    fn dynamic_delay(&mut self, uuid: &str, tick: bool, step: &Step, input: Vec<Node>) -> Vec<Node> {
        let size = step.in_size;
        let interval_ns = self.interval_ns();
        let now = Instant::now();
        let Some(mut st) = self.filter_states.remove(uuid) else { return input };
        let Some(mut d) = st.dd.take().filter(|d| d.enabled) else {
            self.filter_states.insert(uuid.to_owned(), st);
            return input;
        };
        let mut freed = Vec::new();
        // `check_size`
        if d.size != size {
            freed.extend(d.frames.drain(..).map(|f| f.0));
            d.size = size;
        }
        if tick && d.next.is_none_or(|t| now >= t) {
            let interval = std::time::Duration::from_nanos(interval_ns);
            d.next = Some(match d.next {
                Some(t) if now.duration_since(t) < interval => t + interval,
                _ => now + interval,
            });
            let ts = crate::dynamic_delay::video_time();
            let (reuse, old) = d.take_slot(ts);
            freed.extend(old);
            let id = reuse.unwrap_or_else(|| {
                self.next_id += 1;
                self.next_id - 1
            });
            self.engine.render_to_texture(id, size.0, size.1, false, &input);
            d.frames.push_back((id, ts));
            d.last_ts = ts;
        }
        if !freed.is_empty() {
            self.engine.retain_textures(|id| !freed.contains(&id));
        }
        let shown = d.pick(d.last_ts);
        st.dd = Some(d);
        self.filter_states.insert(uuid.to_owned(), st);
        shown
            .map(|tex| Node::Texture {
                xf: Affine2::IDENTITY,
                width: size.0 as f32,
                height: size.1 as f32,
                tex,
                blend: Blend::Premultiplied,
                srgb: false,
                point: false,
            })
            .into_iter()
            .collect()
    }

    /// `replay_filter_offscreen_render` : à chaque image vidéo, la cible
    /// (la chaîne sous le filtre, à sa taille) rendue sur fond transparent
    /// puis relue ; l'image passe telle quelle.
    fn replay_capture(&mut self, uuid: &str, step: &Step, input: Vec<Node>) -> Vec<Node> {
        let (w, h) = step.in_size;
        let interval = std::time::Duration::from_nanos(self.interval_ns());
        let now = Instant::now();
        let mut st = self.filter_states.remove(uuid).unwrap_or_default();
        let mut cap = st.replay.take().unwrap_or_default();
        self.replay_finish(uuid, &mut cap);
        if w > 0 && h > 0 && cap.next.is_none_or(|t| now >= t) {
            cap.next = Some(match cap.next {
                Some(t) if now.duration_since(t) < interval => t + interval,
                _ => now + interval,
            });
            if cap.target.as_ref().is_none_or(|t| t.width != w || t.height != h) {
                cap.target = Some(self.engine.create_target(w, h));
            }
            if let Some(t) = &cap.target {
                self.engine.render(t, &input);
                let r = self.engine.read_start(t);
                cap.pending.push_back((crate::audio::now_ns(), (w, h), r));
            }
        }
        st.replay = Some(cap);
        self.filter_states.insert(uuid.to_owned(), st);
        input
    }

    /// Relectures faites : les images rejoignent les tampons du filtre
    /// (`replay_filter_raw_video`), dans l'ordre.
    fn replay_finish(&self, uuid: &str, cap: &mut ReplayCap) {
        while let Some((ts, (w, h), r)) = cap.pending.front() {
            let Some(data) = self.engine.read_finish(r, false) else { break };
            let img = crate::replay_source::Img::Rgba { width: *w, height: *h, data };
            crate::replay_source::capture(uuid).lock().unwrap_or_else(|e| e.into_inner()).push_rendered(*ts, img);
            cap.pending.pop_front();
        }
    }

    /// Relectures en attente de tous les « Replay Filter » ; ceux dont la
    /// cible n'a pas été rendue à temps sont rendus ici (le module rend la
    /// cible à chaque image, affichée ou non). Rend les sources à rendre.
    pub(crate) fn replay_poll(&mut self) -> Vec<String> {
        let now = Instant::now();
        let mut late = Vec::new();
        let frame = self.frame;
        let keys: Vec<String> =
            self.filter_states.iter().filter(|(_, s)| s.replay.is_some()).map(|(k, _)| k.clone()).collect();
        for k in keys {
            let Some((mut cap, seen)) = self.filter_states.get_mut(&k).and_then(|s| Some((s.replay.take()?, s.seen)))
            else {
                continue;
            };
            self.replay_finish(&k, &mut cap);
            // Rendue par l'aperçu ou une sortie à l'image précédente ou à
            // celle-ci : rien à forcer.
            let rendered = seen != cap.forced && seen + 1 >= frame;
            if cap.next.is_none_or(|t| now >= t) && !rendered {
                late.push(k.clone());
                cap.forced = frame;
            }
            if let Some(s) = self.filter_states.get_mut(&k) {
                s.replay = Some(cap);
            }
        }
        late
    }

    /// Captures des « Replay Filter » : celles des filtres retirés
    /// libérées, celles des filtres de `keep` prêtes (rendues même cachées).
    pub(crate) fn replay_sync(&mut self, keep: &std::collections::HashSet<String>) {
        for (k, s) in self.filter_states.iter_mut() {
            if !keep.contains(k) {
                s.replay = None;
            }
        }
        for k in keep {
            self.filter_states.entry(k.clone()).or_default().replay.get_or_insert_default();
        }
    }

    /// Files de Recursion Effect : celles des filtres retirés libérées,
    /// celles de `reset` vidées (`reset_textures`).
    pub(crate) fn recursion_sync(&mut self, keep: &std::collections::HashSet<String>, reset: &[String]) {
        let gone: Vec<String> = self
            .filter_states
            .iter()
            .filter(|(k, s)| s.rec.is_some() && (!keep.contains(*k) || reset.contains(*k)))
            .map(|(k, _)| k.clone())
            .collect();
        let mut freed = Vec::new();
        for k in gone {
            if let Some(r) = self.filter_states.get_mut(&k).and_then(|s| s.rec.take()) {
                freed.extend(r.textures());
            }
        }
        if !freed.is_empty() {
            self.engine.retain_textures(|id| !freed.contains(&id));
        }
    }

    /// Texture d'une bande de Time Warp Scan (`role` 0 : fond, 1 : cible) :
    /// celle de la paire qui a déjà cette taille, sinon l'autre.
    fn band_texture(&mut self, tws: &mut crate::time_warp_scan::State, role: usize, band: (u32, u32)) -> TexId {
        let pair = tws.bands[role];
        let fits = |id: Option<TexId>| {
            id.is_some_and(|id| self.engine.texture_size(id) == Some((band.0.max(1), band.1.max(1))))
        };
        let slot = if fits(pair[0]) {
            0
        } else if fits(pair[1]) {
            1
        } else {
            1 - tws.last[role]
        };
        tws.last[role] = slot;
        *tws.bands[role][slot].get_or_insert_with(|| {
            self.next_id += 1;
            self.next_id - 1
        })
    }

    /// `processed_frame = false` du filtre « Freeze » `uuid` : capturé de
    /// nouveau à sa prochaine image.
    pub(crate) fn freeze_refresh(&mut self, uuid: &str) {
        if let Some(f) = self.filter_states.get_mut(uuid).and_then(|s| s.freeze.as_mut()) {
            f.processed = false;
        }
    }

    /// Images figées des filtres « Freeze » qui ne sont plus dans `keep`
    /// libérées (`free_textures`).
    pub(crate) fn freeze_sync(&mut self, keep: &std::collections::HashSet<String>) {
        let gone: Vec<String> = self
            .filter_states
            .iter()
            .filter(|(k, s)| s.freeze.is_some() && !keep.contains(*k))
            .map(|(k, _)| k.clone())
            .collect();
        for k in gone {
            if let Some(f) = self.filter_states.get_mut(&k).and_then(|s| s.freeze.take()) {
                self.engine.retain_textures(|id| id != f.tex);
            }
        }
    }

    /// `gpu_delay_filter_tick` et `_render` : une image gardée à chaque
    /// image vidéo (fréquence du profil), la plus ancienne dessinée.
    fn gpu_delay(
        &mut self,
        uuid: &str,
        delay_ms: i64,
        tick: bool,
        step: &Step,
        input: Vec<Node>,
        current: Space,
    ) -> Vec<Node> {
        let size = step.in_size;
        let hdr = step.layer != Space::Srgb;
        let interval_ns = self.interval_ns();
        let now = Instant::now();
        let Some(mut st) = self.filter_states.remove(uuid) else { return input };
        // `gpu_delay_filter_update` (réinitialisation), `check_size`.
        if st.delay.as_ref().is_none_or(|d| d.delay_ms != delay_ms || d.size != size || d.interval_ns != interval_ns) {
            let old = st.delay.take().map(|d| d.frames.into_iter().map(|f| f.0).collect::<Vec<_>>());
            if let Some(old) = old {
                self.engine.retain_textures(|id| !old.contains(&id));
            }
            st.delay = Some(Delay { delay_ms, size, interval_ns, frames: VecDeque::new(), next: None });
        }
        let n = (delay_ms.max(0) as u64 * 1_000_000 / interval_ns.max(1)) as usize;
        let d = st.delay.as_mut().expect("état du délai");
        // Une image vidéo écoulée : la plus ancienne est rendue à nouveau
        // avec l'image actuelle et passe derrière.
        let due = d.next.is_none_or(|t| now >= t);
        if tick && due {
            let interval = std::time::Duration::from_nanos(interval_ns);
            d.next = Some(match d.next {
                Some(t) if now.duration_since(t) < interval => t + interval,
                _ => now + interval,
            });
            let id = if d.frames.len() >= n { d.frames.pop_front().map(|f| f.0) } else { None };
            let id = id.unwrap_or_else(|| {
                self.next_id += 1;
                self.next_id - 1
            });
            self.engine.render_to_texture(id, size.0, size.1, hdr, &input);
            d.frames.push_back((id, true));
        }
        let front = d.frames.front().copied();
        let full = d.frames.len() >= n;
        self.filter_states.insert(uuid.to_owned(), st);
        let Some((front, true)) = front.filter(|_| full) else { return Vec::new() };
        let tex = Node::Texture {
            xf: Affine2::IDENTITY,
            width: size.0 as f32,
            height: size.1 as f32,
            tex: front,
            blend: Blend::Premultiplied,
            srgb: true,
            point: false,
        };
        // `draw_frame` : `DrawTonemap` d'une image étendue en sRGB.
        if step.in_space == Space::Extended && current != Space::Extended {
            let crop = FilterFx::Crop { mul: [1.0, 1.0], add: [0.0, 0.0], repeat: false };
            return vec![filter_node(vec![tex], step, size, crop, (true, true, true))];
        }
        vec![tex]
    }
}

/// Filtres v1 (obsolètes) : sans `video_get_color_space`, donc sRGB.
fn is_v1_filter(v: &str) -> bool {
    matches!(
        v,
        "color_filter"
            | "color_key_filter"
            | "chroma_key_filter"
            | "luma_key_filter"
            | "sharpness_filter"
            | "mask_filter"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sscanf_des_resolutions() {
        assert_eq!(scan_pair("1920x1080", 'x'), Some((1920, 1080)));
        assert_eq!(scan_pair(" 640x 360", 'x'), Some((640, 360)));
        assert_eq!(scan_pair("16:9", 'x'), None);
        assert_eq!(scan_pair("16:9", ':'), Some((16, 9)));
        assert_eq!(scan_pair("Aucune", 'x'), None);
        assert_eq!(scan_pair("1280 x720", 'x'), None);
    }

    #[test]
    fn demi_flottants_de_libobs() {
        assert_eq!(half_from_float(1.0), 0x3C00);
        assert_eq!(half_from_float(0.0), 0);
        assert_eq!(half_from_float(-2.0), 0xC000);
        assert_eq!(half_from_float(0.5), 0x3800);
        assert_eq!(half_from_float(65504.0), 0x7BFF);
        assert_eq!(half_from_float(1e9), 0x7C00);
        assert_eq!(half_from_float(f32::NAN), 0x7FFF);
        // Sous-normal : 2^-24.
        assert_eq!(half_from_float(5.960_464_5e-8), 1);
    }

    #[test]
    fn fichier_cube() {
        let text = b"TITLE \"x\"\n# commentaire\nLUT_3D_SIZE 2\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 1 1 1\n\
            0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n";
        let c = parse_cube(text).expect("cube");
        assert_eq!((c.width, c.is_3d, c.data.len()), (2, true, 32));
        assert_eq!(&c.data[4..8], &[0x3C00, 0, 0, 0x3C00]);
        // Domaine invalide : refusé.
        assert!(parse_cube(b"LUT_3D_SIZE 2\nDOMAIN_MIN 1 0 0\nDOMAIN_MAX 1 1 1\n0 0 0\n").is_none());
        // Entrées manquantes : refusé.
        assert!(parse_cube(b"LUT_3D_SIZE 2\n0 0 0\n1 0 0\n").is_none());
        // 1D, valeurs linéarisées (0,5 sRGB → 0,214).
        let c = parse_cube(b"LUT_1D_SIZE 2\n0.5 0.5 0.5\n1 1 1\n").expect("1D");
        assert_eq!((c.width, c.is_3d), (2, false));
        assert_eq!(c.data[0], half_from_float(srgb_to_linear(0.5)));
    }

    #[test]
    fn lut_png_en_cube() {
        // 512 × 512 : la case z = 9 est en (64, 64) (8 cases par ligne).
        let mut img = vec![0u8; 512 * 512 * 4];
        let i = ((64 * 512 + 64) * 4) as usize;
        img[i..i + 4].copy_from_slice(&[1, 2, 3, 4]);
        let cube = clut_from_png(512, 512, &img).expect("cube");
        let j = (9 * 64 * 64 * 4) as usize;
        assert_eq!(&cube[j..j + 4], &[1, 2, 3, 4]);
        assert!(clut_from_png(256, 256, &img).is_none());
    }

    #[test]
    fn matrices_de_correction() {
        // Réglages neutres : identité.
        let mut s = Data::new();
        crate::props_filters::defaults("color_filter_v2", &mut s);
        let (g, m) = color_matrix_v2(&s);
        assert_eq!(g, 1.0);
        for (r, row) in m.iter().enumerate() {
            for (c, v) in row.iter().enumerate() {
                assert!((v - if r == c { 1.0 } else { 0.0 }).abs() < 1e-5, "{m:?}");
            }
        }
        // Contraste négatif v2 : 1 / (−c + 1) ; v1 : c + 1 et décalage.
        s.set_double("contrast", -1.0);
        assert!((color_matrix_v2(&s).1[0][0] - 0.5).abs() < 1e-6);
        let mut s1 = Data::new();
        crate::props_filters::defaults("color_filter", &mut s1);
        s1.set_double("contrast", 0.5);
        let (_, m1) = color_matrix_v1(&s1);
        assert!((m1[0][0] - 1.5).abs() < 1e-6 && (m1[3][0] + 0.25).abs() < 1e-6, "{m1:?}");
        // Gamma : négatif → −g + 1.
        s.set_double("gamma", -1.0);
        assert_eq!(color_matrix_v2(&s).0, 2.0);
    }

    #[test]
    fn plan_de_mise_a_l_echelle() {
        let mut s = Data::new();
        crate::props_filters::defaults("scale_filter", &mut s);
        // « Aucune » : rien.
        assert!(scale_plan(&s, (1920, 1080), (100, 100)).is_none());
        s.set_string("resolution", "60x50");
        let (o, fx) = scale_plan(&s, (1920, 1080), (100, 100)).expect("plan");
        assert_eq!(o, (60, 50));
        assert_eq!(fx, FilterFx::Scale { kind: ScaleKind::Bicubic, undistort: None });
        // Moins de la moitié : lowres (sauf point).
        s.set_string("resolution", "40x40");
        assert!(matches!(
            scale_plan(&s, (0, 0), (100, 100)),
            Some((_, FilterFx::Scale { kind: ScaleKind::Lowres, .. }))
        ));
        s.set_string("sampling", "point");
        assert!(matches!(
            scale_plan(&s, (0, 0), (100, 100)),
            Some((_, FilterFx::Scale { kind: ScaleKind::Point, .. }))
        ));
        // Rapport seul : élargi.
        s.set_string("resolution", "16:9");
        s.set_string("sampling", "lanczos");
        s.set_bool("undistort", true);
        let (o, fx) = scale_plan(&s, (0, 0), (100, 100)).expect("plan");
        assert_eq!(o, (177, 100));
        let FilterFx::Scale { kind, undistort } = fx else { panic!() };
        assert_eq!(kind, ScaleKind::Lanczos);
        assert!((undistort.unwrap() - 16.0 / 9.0).abs() < 1e-6);
        // Même rapport : rien.
        assert!(scale_plan(&s, (0, 0), (160, 90)).is_none());
        s.set_string("resolution", "Résolution de base (canevas)");
        s.set_string("sampling", "area");
        assert!(matches!(
            scale_plan(&s, (1920, 1080), (100, 100)),
            Some(((1920, 1080), FilterFx::Scale { kind: ScaleKind::AreaUpscale, .. }))
        ));
    }

    #[test]
    fn masque_proportionnel() {
        // Source 200 × 100, masque carré : le masque couvre la hauteur.
        let (mul, add) = mask_fit((200, 100), (50, 50));
        assert_eq!(mul, [2.0, 1.0]);
        assert_eq!(add, [-0.5, 0.0]);
    }

    #[test]
    fn couleurs_cles() {
        let mut s = Data::new();
        s.set_string("key_color_type", "blue");
        assert_eq!(key_color(&s, false), 0xFF0000);
        assert_eq!(key_color(&s, true), 0xFF9900);
        s.set_string("key_color_type", "red");
        s.set_int("key_color", 0x123456);
        assert_eq!(key_color(&s, false), 0x0000FF);
        assert_eq!(key_color(&s, true), 0x123456);
        let mut s = Data::new();
        s.set_int("opacity", 50);
        let (c, ..) = key_color_settings(&s, true);
        assert!((c[3] - 127.0 / 255.0).abs() < 1e-6);
    }
}
