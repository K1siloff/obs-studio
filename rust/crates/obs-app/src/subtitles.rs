//! Sous-titres posés sur l'image d'un média (source VLC, « Activer les
//! sous-titres ») : images des sous-titres PGS, DVD et DVB mises à
//! l'échelle de la vidéo ; texte (SRT, ASS, mov_text) en blanc à contour
//! noir, centré en bas, à une taille proportionnelle à la hauteur de
//! l'image, comme le rendu par défaut de VLC.

use crate::media::VideoFrame;
use obs_platform::encode::{SubCue, SubRect};
use std::collections::HashMap;
use std::sync::Arc;

/// Texte rendu : largeur, hauteur, RGBA non prémultiplié.
type Rendered = Option<(u32, u32, Vec<u8>)>;

#[derive(Default)]
pub(crate) struct Overlay {
    cues: Vec<SubCue>,
    text_cache: HashMap<(String, u32, u32), Rendered>,
    last_pts: i64,
    /// Sous-titres d'un fichier à part, gardés tout le temps.
    file: Vec<SubCue>,
}

/// Extensions de sous-titres que VLC cherche à côté d'une vidéo (celles
/// qu'on sait lire).
const EXTERNAL: [&str; 5] = ["srt", "vtt", "ass", "ssa", "sub"];

/// Fichiers de sous-titres d'une vidéo, comme `sub-autodetect-file` de
/// VLC : même dossier, nom qui commence par celui de la vidéo ; le nom
/// exact d'abord, puis les autres (`film.fr.srt`) dans l'ordre alphabétique.
pub(crate) fn external_files(video: &str) -> Vec<std::path::PathBuf> {
    if video.contains("://") {
        return Vec::new();
    }
    let p = std::path::Path::new(video);
    let (Some(dir), Some(stem)) = (p.parent(), p.file_stem().map(|s| s.to_string_lossy().to_lowercase())) else {
        return Vec::new();
    };
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut found: Vec<(bool, String, std::path::PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let ext = path.extension()?.to_string_lossy().to_lowercase();
            if !EXTERNAL.contains(&ext.as_str()) {
                return None;
            }
            let s = path.file_stem()?.to_string_lossy().to_lowercase();
            let name = path.file_name()?.to_string_lossy().to_lowercase();
            s.starts_with(&stem).then(|| (s != stem, name, path))
        })
        .collect();
    found.sort();
    found.into_iter().map(|(_, _, p)| p).collect()
}

/// `00:01:02,500`, `01:02.500` ou `0:01:02.50` (ASS) en nanosecondes.
fn timestamp(s: &str) -> Option<i64> {
    let s = s.trim().replace(',', ".");
    let parts: Vec<&str> = s.split(':').collect();
    let (h, m, sec) = match parts.as_slice() {
        [h, m, s] => (h.parse::<i64>().ok()?, m.parse::<i64>().ok()?, *s),
        [m, s] => (0, m.parse::<i64>().ok()?, *s),
        _ => return None,
    };
    let secs: f64 = sec.parse().ok()?;
    Some((h * 3600 + m * 60) * 1_000_000_000 + (secs * 1e9).round() as i64)
}

/// Sous-titres d'un fichier SRT, WebVTT, ASS ou SSA (texte seul ; balises
/// retirées).
pub(crate) fn read_file(path: &std::path::Path) -> Vec<SubCue> {
    let Ok(bytes) = std::fs::read(path) else { return Vec::new() };
    let text = String::from_utf8(bytes.clone()).unwrap_or_else(|_| bytes.iter().map(|&b| b as char).collect());
    parse(&text, &path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default())
}

pub(crate) fn parse(text: &str, ext: &str) -> Vec<SubCue> {
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let cue = |start, end, t: String| SubCue { start, end: Some(end), canvas: (0, 0), rects: vec![SubRect::Text(t)] };
    let mut out = Vec::new();
    if ext == "ass" || ext == "ssa" {
        for l in text.lines() {
            let Some(rest) = l.strip_prefix("Dialogue:") else { continue };
            // Layer,Start,End,Style,Name,MarginL,MarginR,MarginV,Effect,Text
            let f: Vec<&str> = rest.splitn(10, ',').collect();
            if f.len() < 10 {
                continue;
            }
            let (Some(a), Some(b)) = (timestamp(f[1]), timestamp(f[2])) else { continue };
            let t = obs_platform::encode::ass_text(&format!("0,0,,,0,0,0,,{}", f[9]));
            if !t.is_empty() {
                out.push(cue(a, b, t));
            }
        }
    } else {
        // SRT et WebVTT : blocs séparés d'une ligne vide, « début --> fin ».
        for block in text.split("\n\n") {
            let mut lines = block.lines().skip_while(|l| !l.contains("-->"));
            let Some(times) = lines.next() else { continue };
            let Some((a, b)) = times.split_once("-->") else { continue };
            let b = b.split_whitespace().next().unwrap_or("");
            let (Some(a), Some(b)) = (timestamp(a), timestamp(b)) else { continue };
            let t: Vec<String> = lines.map(strip_tags).filter(|l| !l.trim().is_empty()).collect();
            if !t.is_empty() {
                out.push(cue(a, b, t.join("\n")));
            }
        }
    }
    out.sort_by_key(|c| c.start);
    out
}

/// Balises `<i>`, `<font …>`, `{\\an8}` retirées.
fn strip_tags(l: &str) -> String {
    let mut out = String::new();
    let mut skip: Option<char> = None;
    for c in l.chars() {
        match (skip, c) {
            (None, '<') => skip = Some('>'),
            (None, '{') => skip = Some('}'),
            (Some(end), c) if c == end => skip = None,
            (None, c) => out.push(c),
            _ => {}
        }
    }
    out.trim().to_owned()
}

/// Fin effective du sous-titre `i` : la sienne, sinon le début du
/// suivant.
fn end_of(cues: &[SubCue], i: usize) -> i64 {
    let c = &cues[i];
    c.end.unwrap_or_else(|| cues[i + 1..].iter().find(|n| n.start > c.start).map_or(i64::MAX, |n| n.start))
}

impl Overlay {
    /// Sous-titres d'un fichier à part, décalés du début de la vidéo
    /// (`offset`, ns).
    pub(crate) fn preload(&mut self, cues: Vec<SubCue>, offset: i64) {
        self.file = cues
            .into_iter()
            .map(|mut c| {
                c.start += offset;
                c.end = c.end.map(|e| e + offset);
                c
            })
            .collect();
        self.cues = self.file.clone();
    }

    /// Sous-titres actifs à `pts` (ns), dans l'ordre de leur début.
    pub(crate) fn active(&self, pts: i64) -> Vec<&SubCue> {
        (0..self.cues.len())
            .filter(|&i| self.cues[i].start <= pts && pts < end_of(&self.cues, i) && !self.cues[i].rects.is_empty())
            .map(|i| &self.cues[i])
            .collect()
    }

    /// Nouveaux sous-titres décodés (un même sous-titre n'est gardé
    /// qu'une fois).
    pub(crate) fn add(&mut self, cues: Vec<SubCue>) {
        for c in cues {
            if !self.cues.contains(&c) {
                self.cues.push(c);
            }
        }
        self.cues.sort_by_key(|c| c.start);
    }

    /// L'image à `pts`, avec les sous-titres décodés depuis la précédente
    /// (`fresh`) ; un retour en arrière (boucle, recherche) oublie les
    /// anciens, que le lecteur redonne.
    pub(crate) fn apply(&mut self, frame: Arc<VideoFrame>, pts: i64, fresh: Vec<SubCue>) -> Arc<VideoFrame> {
        if pts + 500_000_000 < self.last_pts {
            self.cues = self.file.clone();
        }
        self.add(fresh);
        self.last_pts = pts;
        // Les sous-titres finis depuis plus d'une seconde s'oublient (ceux
        // d'un fichier à part restent pour la boucle).
        let keep: Vec<bool> = (0..self.cues.len())
            .map(|i| !self.file.is_empty() || end_of(&self.cues, i) >= pts - 1_000_000_000)
            .collect();
        let mut k = keep.iter();
        self.cues.retain(|_| *k.next().unwrap_or(&true));
        let active: Vec<SubCue> = self.active(pts).into_iter().cloned().collect();
        if active.is_empty() {
            return frame;
        }
        let (w, h) = (frame.width, frame.height);
        let mut rgba = frame.rgba.clone();
        let mut lines = Vec::new();
        for c in &active {
            let (cw, ch) = if c.canvas.0 > 0 && c.canvas.1 > 0 { c.canvas } else { (w, h) };
            for r in &c.rects {
                match r {
                    SubRect::Bitmap { x, y, w: bw, h: bh, rgba: src } => {
                        let sx = w as f32 / cw as f32;
                        let sy = h as f32 / ch as f32;
                        let dx = (*x as f32 * sx) as i32;
                        let dy = (*y as f32 * sy) as i32;
                        let dw = (*bw as f32 * sx).round().max(1.0) as u32;
                        let dh = (*bh as f32 * sy).round().max(1.0) as u32;
                        blend(&mut rgba, (w, h), (dx, dy), (dw, dh), src, (*bw, *bh));
                    }
                    SubRect::Text(t) => lines.push(t.clone()),
                }
            }
        }
        if !lines.is_empty() {
            let text = lines.join("\n");
            let img = self.text_cache.entry((text.clone(), w, h)).or_insert_with(|| render_text(&text, w, h)).clone();
            if let Some((tw, th, src)) = img {
                // Centré, posé à un vingtième de la hauteur du bas.
                let dx = (w as i32 - tw as i32) / 2;
                let dy = h as i32 - th as i32 - (h as i32 / 20);
                blend(&mut rgba, (w, h), (dx, dy), (tw, th), &src, (tw, th));
            }
        }
        Arc::new(VideoFrame { width: w, height: h, rgba })
    }
}

/// `src` (RGBA, `ssize`) étiré au plus proche dans `dsize` et posé en
/// `pos` sur `dst` (alpha non prémultiplié).
fn blend(dst: &mut [u8], size: (u32, u32), pos: (i32, i32), dsize: (u32, u32), src: &[u8], ssize: (u32, u32)) {
    let (w, h) = (size.0 as i32, size.1 as i32);
    for yy in 0..dsize.1 as i32 {
        let y = pos.1 + yy;
        if !(0..h).contains(&y) {
            continue;
        }
        let sy = (yy as u64 * u64::from(ssize.1) / u64::from(dsize.1)) as usize;
        for xx in 0..dsize.0 as i32 {
            let x = pos.0 + xx;
            if !(0..w).contains(&x) {
                continue;
            }
            let sx = (xx as u64 * u64::from(ssize.0) / u64::from(dsize.0)) as usize;
            let si = (sy * ssize.0 as usize + sx) * 4;
            let Some(s) = src.get(si..si + 4) else { continue };
            let a = u32::from(s[3]);
            if a == 0 {
                continue;
            }
            let di = (y as usize * size.0 as usize + x as usize) * 4;
            for c in 0..3 {
                let d = u32::from(dst[di + c]);
                dst[di + c] = ((u32::from(s[c]) * a + d * (255 - a) + 127) / 255) as u8;
            }
            dst[di + 3] = dst[di + 3].max(s[3]);
        }
    }
}

/// Texte des sous-titres dessiné par GDI+ (blanc, contour noir), en RGBA.
#[cfg(windows)]
fn render_text(text: &str, w: u32, h: u32) -> Rendered {
    use obs_platform::text::{Align, TextParams, VAlign};
    let size = (h / 18).max(12) as i32;
    let p = TextParams {
        text: text.to_owned(),
        face: "Arial".into(),
        face_size: size,
        bold: false,
        italic: false,
        underline: false,
        strikeout: false,
        color: 0xFF_FFFF,
        opacity: 100,
        color2: 0xFF_FFFF,
        opacity2: 100,
        gradient_dir: 0.0,
        bk_color: 0,
        bk_opacity: 0,
        align: Align::Center,
        valign: VAlign::Bottom,
        vertical: false,
        antialiasing: true,
        use_outline: true,
        outline_size: (size as f32 / 12.0).max(2.0),
        outline_color: 0,
        outline_opacity: 100,
        use_extents: true,
        old_extents: false,
        wrap: true,
        extents_cx: w * 9 / 10,
        extents_cy: h / 2,
    };
    let img = obs_platform::text::render(&p)?;
    let rgba = img.bgra.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0], p[3]]).collect();
    Some((img.width, img.height, rgba))
}

#[cfg(not(windows))]
fn render_text(_: &str, _: u32, _: u32) -> Rendered {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cue(start: i64, end: Option<i64>, text: &str) -> SubCue {
        SubCue {
            start,
            end,
            canvas: (0, 0),
            rects: if text.is_empty() { Vec::new() } else { vec![SubRect::Text(text.into())] },
        }
    }

    #[test]
    fn sous_titres_actifs() {
        let mut o = Overlay::default();
        o.add(vec![
            cue(1_000, Some(2_000), "un"),
            cue(1_500, Some(3_000), "deux"),
            cue(5_000, None, "pgs"),
            cue(6_000, None, ""),
        ]);
        let names = |o: &Overlay, t| {
            o.active(t)
                .iter()
                .map(|c| match &c.rects[0] {
                    SubRect::Text(s) => s.clone(),
                    SubRect::Bitmap { .. } => String::new(),
                })
                .collect::<Vec<_>>()
        };
        assert!(names(&o, 999).is_empty());
        assert_eq!(names(&o, 1_600), ["un", "deux"]);
        assert_eq!(names(&o, 2_000), ["deux"]);
        assert_eq!(names(&o, 5_999), ["pgs"], "sans fin : jusqu'au suivant");
        assert!(names(&o, 6_000).is_empty(), "un sous-titre vide efface");
    }

    #[test]
    fn image_posee_a_l_echelle() {
        let mut o = Overlay::default();
        let frame = Arc::new(VideoFrame { width: 8, height: 4, rgba: [0u8, 0, 0, 255].repeat(32) });
        o.add(vec![SubCue {
            start: 0,
            end: Some(10),
            canvas: (4, 2),
            rects: vec![SubRect::Bitmap { x: 2, y: 1, w: 1, h: 1, rgba: vec![255, 0, 0, 255] }],
        }]);
        let out = o.apply(frame.clone(), 5, Vec::new());
        let px = |f: &VideoFrame, x: usize, y: usize| f.rgba[(y * 8 + x) * 4..][..3].to_vec();
        // Cadre 4×2 sur une image 8×4 : le point (2, 1) couvre (4..6, 2..4).
        assert_eq!(px(&out, 4, 2), [255, 0, 0]);
        assert_eq!(px(&out, 5, 3), [255, 0, 0]);
        assert_eq!(px(&out, 3, 2), [0, 0, 0]);
        assert_eq!(px(&out, 4, 1), [0, 0, 0]);
        assert!(
            Arc::ptr_eq(&o.apply(frame.clone(), 2_000_000_000, Vec::new()), &frame),
            "rien d'actif : image inchangée"
        );
        // Retour au début (boucle) : l'ancien oublié, le redécodé gardé une
        // seule fois.
        let again = SubCue { start: 0, end: Some(10), canvas: (4, 2), rects: Vec::new() };
        o.apply(frame.clone(), 0, vec![again.clone(), again]);
        assert_eq!(o.cues.len(), 1);
    }

    #[test]
    fn fichiers_de_sous_titres() {
        let srt = "1\r\n00:00:01,000 --> 00:00:02,500\r\n<i>Bonjour</i>\r\nà tous\r\n\r\n2\r\n00:00:03,000 --> 00:00:04,000\r\n{\\an8}Haut\r\n";
        let c = parse(srt, "srt");
        assert_eq!(c.len(), 2);
        assert_eq!((c[0].start, c[0].end), (1_000_000_000, Some(2_500_000_000)));
        assert_eq!(c[0].rects, [SubRect::Text("Bonjour\nà tous".into())]);
        assert_eq!(c[1].rects, [SubRect::Text("Haut".into())]);
        let vtt = "WEBVTT\n\n00:01.000 --> 00:02.000 align:start\nSalut\n";
        assert_eq!(parse(vtt, "vtt")[0].start, 1_000_000_000);
        let ass = "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:05.50,0:00:06.00,Default,,0,0,0,,{\\b1}Gras, puis\\Nligne\n";
        let a = parse(ass, "ass");
        assert_eq!((a[0].start, a[0].end), (5_500_000_000, Some(6_000_000_000)));
        assert_eq!(a[0].rects, [SubRect::Text("Gras, puis\nligne".into())]);
        let dir = std::env::temp_dir().join(format!("obs-rs-subs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["film.mkv", "film.srt", "film.fr.ass", "film.en.srt", "autre.srt", "film.txt"] {
            std::fs::write(dir.join(f), "").unwrap();
        }
        let names: Vec<String> = external_files(&dir.join("film.mkv").to_string_lossy())
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["film.srt", "film.en.srt", "film.fr.ass"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn texte_d_ass() {
        assert_eq!(
            obs_platform::encode::ass_text("0,0,Default,,0,0,0,,{\\i1}Bonjour,{\\i0}\\Nle monde"),
            "Bonjour,\nle monde"
        );
    }
}
