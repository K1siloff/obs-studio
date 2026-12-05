//! Source texte d'OBS (`plugins/obs-text/gdiplus/obs-text.cpp`) : mesure et
//! dessin par GDI+, avec les mêmes appels (`MeasureString`,
//! `DrawString`, `AddString` pour le contour, dégradé linéaire), pour une
//! image BGRA non prémultipliée identique à celle d'OBS.

/// `Align`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

/// `VAlign`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VAlign {
    #[default]
    Top,
    Center,
    Bottom,
}

/// Réglages lus par `TextSource::Update` (couleurs déjà en `0xBBGGRR`,
/// c'est-à-dire après `rgb_to_bgr`, comme dans le C).
#[derive(Clone, Debug, PartialEq)]
pub struct TextParams {
    /// Texte final : `GetMainString`, saut de ligne final et
    /// `TransformText` déjà appliqués.
    pub text: String,
    pub face: String,
    pub face_size: i32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikeout: bool,
    pub color: u32,
    pub opacity: u32,
    pub color2: u32,
    pub opacity2: u32,
    pub gradient_dir: f32,
    pub bk_color: u32,
    pub bk_opacity: u32,
    pub align: Align,
    pub valign: VAlign,
    pub vertical: bool,
    pub antialiasing: bool,
    pub use_outline: bool,
    pub outline_size: f32,
    pub outline_color: u32,
    pub outline_opacity: u32,
    pub use_extents: bool,
    pub old_extents: bool,
    pub wrap: bool,
    pub extents_cx: u32,
    pub extents_cy: u32,
}

const MIN_SIZE_CX: i32 = 2;
const MIN_SIZE_CY: i32 = 2;
const MAX_SIZE_CX: i32 = 16384;
const MAX_SIZE_CY: i32 = 16384;
const MAX_AREA: i64 = 4096 * 4096;
/// `EPSILON` de `math-defs.h`.
const EPSILON: f32 = 1e-4;

/// `get_alpha_val`
fn alpha_val(opacity: u32) -> u32 {
    ((opacity.wrapping_mul(255) / 100) & 0xFF) << 24
}

/// `calc_color` : `0xAARRGGBB` de GDI+ à partir d'une couleur `0xBBGGRR`
/// d'OBS passée par `rgb_to_bgr` (donc `0xRRGGBB`).
fn calc_color(color: u32, opacity: u32) -> u32 {
    (color & 0xFFFFFF) | alpha_val(opacity)
}

/// `rgb_to_bgr`
pub fn rgb_to_bgr(rgb: u32) -> u32 {
    ((rgb & 0xFF) << 16) | (rgb & 0xFF00) | ((rgb & 0xFF0000) >> 16)
}

/// `GetMainString` : en mode journal de discussion, les `lines` dernières
/// lignes.
pub fn main_string(s: &str, chatlog: bool, lines: i32) -> &str {
    if !chatlog || lines == 0 || s.is_empty() {
        return s;
    }
    let b = s.as_bytes();
    let mut lines = lines;
    let mut i = b.len();
    while i > 0 {
        i -= 1;
        if b[i] == b'\n' && i + 1 < b.len() {
            lines -= 1;
            if lines == 0 {
                break;
            }
        }
    }
    if b[i] == b'\n' { &s[i + 1..] } else { &s[i..] }
}

/// `TransformText` : 1 majuscules, 2 minuscules, 3 majuscule en tête de mot.
pub fn transform_text(text: &str, mode: i64) -> String {
    match mode {
        1 => text.to_uppercase(),
        2 => text.to_lowercase(),
        3 => {
            let mut upper = true;
            let mut out = String::with_capacity(text.len());
            for c in text.chars() {
                let (u, l): (String, String) = (c.to_uppercase().collect(), c.to_lowercase().collect());
                if upper && l != u {
                    upper = false;
                    out.push_str(&u);
                } else if l != u {
                    out.push_str(&l);
                } else {
                    upper = c.is_whitespace();
                    out.push(c);
                }
            }
            out
        }
        _ => text.to_owned(),
    }
}

/// Image rendue : largeur, hauteur et pixels BGRA (non prémultipliés,
/// `PixelFormat32bppARGB`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextImage {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

#[cfg(windows)]
pub use imp::render;

#[cfg(windows)]
mod imp {
    use super::*;
    use std::sync::OnceLock;
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateFontIndirectW, DeleteDC, DeleteObject, HDC, HFONT, LOGFONTW,
    };
    use windows::Win32::Graphics::GdiPlus::*;
    use windows::core::PCWSTR;

    /// `GdiplusStartup`, une fois pour tout le programme (`obs_module_load`).
    fn startup() -> bool {
        static TOKEN: OnceLock<bool> = OnceLock::new();
        *TOKEN.get_or_init(|| {
            let input = GdiplusStartupInput { GdiplusVersion: 1, ..Default::default() };
            let mut token = 0usize;
            // SAFETY : structures valides, appel unique.
            let st = unsafe { GdiplusStartup(&mut token, &input, std::ptr::null_mut()) };
            st == Status(0)
        })
    }

    /// Ressources GDI+ libérées à la fin, quoi qu'il arrive.
    #[derive(Default)]
    struct Res {
        hdc: Option<HDC>,
        hfont: Option<HFONT>,
        graphics: Vec<*mut GpGraphics>,
        font: Option<*mut GpFont>,
        format: Option<*mut GpStringFormat>,
        bitmap: Option<*mut GpBitmap>,
        brushes: Vec<*mut GpBrush>,
        family: Option<*mut GpFontFamily>,
        path: Option<*mut GpPath>,
        pen: Option<*mut GpPen>,
    }

    impl Drop for Res {
        fn drop(&mut self) {
            // SAFETY : chaque pointeur vient de l'appel GDI+ correspondant et
            // n'est libéré qu'ici.
            unsafe {
                if let Some(p) = self.pen {
                    GdipDeletePen(p);
                }
                if let Some(p) = self.path {
                    GdipDeletePath(p);
                }
                if let Some(f) = self.family {
                    GdipDeleteFontFamily(f);
                }
                for b in &self.brushes {
                    GdipDeleteBrush(*b);
                }
                for g in &self.graphics {
                    GdipDeleteGraphics(*g);
                }
                if let Some(b) = self.bitmap {
                    GdipDisposeImage(b as *mut GpImage);
                }
                if let Some(f) = self.format {
                    GdipDeleteStringFormat(f);
                }
                if let Some(f) = self.font {
                    GdipDeleteFont(f);
                }
                if let Some(h) = self.hfont {
                    let _ = DeleteObject(h.into());
                }
                if let Some(h) = self.hdc {
                    let _ = DeleteDC(h);
                }
            }
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// `RectF` du C++ à partir d'un point (`MeasureString(…, PointF, …)`).
    fn rect(x: f32, y: f32, w: f32, h: f32) -> RectF {
        RectF { X: x, Y: y, Width: w, Height: h }
    }

    /// `TextSource::RenderText` (avec `UpdateFont`, `GetStringFormat`,
    /// `CalculateTextSizes`, `RemoveNewlinePadding`, `SetAntiAliasing` et
    /// `RenderOutlineText`).
    pub fn render(p: &TextParams) -> Option<TextImage> {
        if !startup() {
            return None;
        }
        let mut r = Res::default();
        // SAFETY : appels GDI+ et GDI dans l'ordre du C, pointeurs tenus par
        // `Res` jusqu'à la fin de la fonction ; tampons alloués ici.
        unsafe {
            let hdc = CreateCompatibleDC(None);
            r.hdc = Some(hdc);
            let mut graphics = std::ptr::null_mut();
            GdipCreateFromHDC(hdc, &mut graphics);
            r.graphics.push(graphics);

            // UpdateFont
            let mut lf = LOGFONTW {
                lfHeight: p.face_size,
                lfWeight: if p.bold { 700 } else { 0 },
                lfItalic: p.italic as u8,
                lfUnderline: p.underline as u8,
                lfStrikeOut: p.strikeout as u8,
                ..Default::default()
            };
            lf.lfQuality = windows::Win32::Graphics::Gdi::ANTIALIASED_QUALITY;
            lf.lfCharSet = windows::Win32::Graphics::Gdi::DEFAULT_CHARSET;
            let set_face = |lf: &mut LOGFONTW, face: &str| {
                lf.lfFaceName = [0; 32];
                for (d, c) in lf.lfFaceName.iter_mut().take(31).zip(face.encode_utf16()) {
                    *d = c;
                }
            };
            let mut hfont = HFONT::default();
            if !p.face.is_empty() {
                set_face(&mut lf, &p.face);
                hfont = CreateFontIndirectW(&lf);
            }
            if hfont.is_invalid() {
                set_face(&mut lf, "Arial");
                hfont = CreateFontIndirectW(&lf);
            }
            if hfont.is_invalid() {
                return None;
            }
            r.hfont = Some(hfont);
            // Font(HDC, HFONT) : LOGFONT relu sur la police créée.
            let mut font = std::ptr::null_mut();
            GdipCreateFontFromLogfontW(hdc, &lf, &mut font);
            if font.is_null() {
                return None;
            }
            r.font = Some(font);

            // StringFormat(StringFormat::GenericTypographic()) puis GetStringFormat.
            let mut generic = std::ptr::null_mut();
            GdipStringFormatGetGenericTypographic(&mut generic);
            let mut format = std::ptr::null_mut();
            GdipCloneStringFormat(generic, &mut format);
            r.format = Some(format);
            let mut flags = StringFormatFlagsNoFitBlackBox.0;
            if !p.use_extents || p.old_extents {
                flags |= 0x0800; // StringFormatFlagsMeasureTrailingSpaces
            }
            if p.vertical {
                flags |= 0x0002 | 0x0001; // DirectionVertical | DirectionRightToLeft
            }
            GdipSetStringFormatFlags(format, flags);
            GdipSetStringFormatTrimming(format, StringTrimmingWord);
            let (near, center, far) = (StringAlignment(0), StringAlignment(1), StringAlignment(2));
            match p.align {
                Align::Left if p.vertical => GdipSetStringFormatLineAlign(format, far),
                Align::Left => GdipSetStringFormatAlign(format, near),
                Align::Center if p.vertical => GdipSetStringFormatLineAlign(format, center),
                Align::Center => GdipSetStringFormatAlign(format, center),
                Align::Right if p.vertical => GdipSetStringFormatLineAlign(format, near),
                Align::Right => GdipSetStringFormatAlign(format, far),
            };
            match p.valign {
                VAlign::Top if p.vertical => GdipSetStringFormatAlign(format, near),
                VAlign::Top => GdipSetStringFormatLineAlign(format, near),
                VAlign::Center if p.vertical => GdipSetStringFormatAlign(format, center),
                VAlign::Center => GdipSetStringFormatLineAlign(format, center),
                VAlign::Bottom if p.vertical => GdipSetStringFormatAlign(format, far),
                VAlign::Bottom => GdipSetStringFormatLineAlign(format, far),
            };

            let text = wide(&p.text);
            let tlen = text.len() as i32 - 1;
            let measure = |s: &[u16], len: i32, layout: RectF| -> RectF {
                let mut out = RectF::default();
                GdipMeasureString(
                    graphics,
                    PCWSTR(s.as_ptr()),
                    len,
                    font,
                    &layout,
                    format,
                    &mut out,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                );
                out
            };

            // CalculateTextSizes
            let mut bbox = RectF::default();
            let mut temp = RectF::default();
            if tlen > 0 {
                if p.use_extents && p.wrap {
                    let mut layout = rect(0.0, 0.0, p.extents_cx as f32, p.extents_cy as f32);
                    if p.use_outline {
                        layout.Width -= p.outline_size;
                        layout.Height -= p.outline_size;
                    }
                    // Longueur + 1 : le zéro final compte, comme dans le C.
                    bbox = measure(&text, tlen + 1, layout);
                    temp = bbox;
                } else {
                    bbox = measure(&text, tlen + 1, rect(0.0, 0.0, 0.0, 0.0));
                    temp = bbox;
                    bbox.X = 0.0;
                    bbox.Y = 0.0;
                    // RemoveNewlinePadding
                    let w1 = wide("W");
                    let w2 = wide("W\n");
                    let before = measure(&w1, 2, rect(0.0, 0.0, 0.0, 0.0));
                    let after = measure(&w2, 3, rect(0.0, 0.0, 0.0, 0.0));
                    let mut offset_cx = after.Width - before.Width;
                    let mut offset_cy = after.Height - before.Height;
                    if !p.vertical {
                        if offset_cx >= 1.0 {
                            offset_cx -= 1.0;
                        }
                        if p.valign == VAlign::Center {
                            bbox.Y -= offset_cy * 0.5;
                        } else if p.valign == VAlign::Bottom {
                            bbox.Y -= offset_cy;
                        }
                    } else {
                        if offset_cy >= 1.0 {
                            offset_cy -= 1.0;
                        }
                        if p.align == Align::Center {
                            bbox.X -= offset_cx * 0.5;
                        } else if p.align == Align::Right {
                            bbox.X -= offset_cx;
                        }
                    }
                    bbox.Width -= offset_cx;
                    bbox.Height -= offset_cy;
                    if p.use_outline {
                        bbox.Width += p.outline_size;
                        bbox.Height += p.outline_size;
                    }
                }
            }
            let (mut cx, mut cy): (i32, i32);
            if p.vertical {
                if bbox.Width < p.face_size as f32 {
                    cx = p.face_size;
                    bbox.Width = p.face_size as f32;
                } else {
                    cx = (bbox.Width + EPSILON) as i32;
                }
                cy = (bbox.Height + EPSILON) as i32;
            } else {
                if bbox.Height < p.face_size as f32 {
                    cy = p.face_size;
                    bbox.Height = p.face_size as f32;
                } else {
                    cy = (bbox.Height + EPSILON) as i32;
                }
                cx = (bbox.Width + EPSILON) as i32;
            }
            if p.use_extents {
                cx = p.extents_cx as i32;
                cy = p.extents_cy as i32;
                if !p.old_extents && !p.wrap {
                    let (ecx, ecy) = (p.extents_cx as f32, p.extents_cy as f32);
                    match p.align {
                        Align::Center => bbox.X += (ecx - bbox.Width) / 2.0,
                        Align::Right => bbox.X += ecx - bbox.Width,
                        Align::Left => {}
                    }
                    match p.valign {
                        VAlign::Center => bbox.Y += (ecy - bbox.Height) / 2.0,
                        VAlign::Bottom => bbox.Y += ecy - bbox.Height,
                        VAlign::Top => {}
                    }
                }
            }
            cx += cx % 2;
            cy += cy % 2;
            let total = cx as i64 * cy as i64;
            cx = cx.clamp(MIN_SIZE_CX, MAX_SIZE_CX);
            cy = cy.clamp(MIN_SIZE_CY, MAX_SIZE_CY);
            if total > MAX_AREA {
                if cx > cy {
                    cx = (MAX_AREA / cy as i64) as i32;
                } else {
                    cy = (MAX_AREA / cx as i64) as i32;
                }
            }
            bbox.Width = temp.Width;
            bbox.Height = temp.Height;

            // RenderText
            let mut bits = vec![0u8; (cx * cy * 4) as usize];
            let mut bitmap = std::ptr::null_mut();
            GdipCreateBitmapFromScan0(cx, cy, 4 * cx, 0x0026_200A, Some(bits.as_mut_ptr()), &mut bitmap);
            if bitmap.is_null() {
                return None;
            }
            r.bitmap = Some(bitmap);
            let mut g = std::ptr::null_mut();
            GdipGetImageGraphicsContext(bitmap as *mut GpImage, &mut g);
            r.graphics.push(g);
            let mut brush = std::ptr::null_mut();
            let area = rect(0.0, 0.0, cx as f32, cy as f32);
            GdipCreateLineBrushFromRectWithAngle(
                &area,
                calc_color(p.color, p.opacity),
                calc_color(p.color2, p.opacity2),
                p.gradient_dir,
                true,
                WrapModeTile,
                &mut brush,
            );
            r.brushes.push(brush as *mut GpBrush);
            let mut full_bk = p.bk_color & 0xFFFFFF;
            if tlen > 0 || p.use_extents {
                full_bk |= alpha_val(p.bk_opacity);
            }
            if (cx as f32 > bbox.Width || cy as f32 > bbox.Height) && !p.use_extents {
                GdipGraphicsClear(g, 0);
                let mut bk = std::ptr::null_mut();
                GdipCreateSolidFill(full_bk, &mut bk);
                r.brushes.push(bk as *mut GpBrush);
                GdipFillRectangle(g, bk as *mut GpBrush, bbox.X, bbox.Y, bbox.Width, bbox.Height);
            } else {
                GdipGraphicsClear(g, full_bk);
            }
            GdipSetCompositingMode(g, CompositingModeSourceOver);
            if p.antialiasing {
                GdipSetTextRenderingHint(g, TextRenderingHintAntiAlias);
                GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            } else {
                GdipSetTextRenderingHint(g, TextRenderingHintSingleBitPerPixel);
                GdipSetSmoothingMode(g, SmoothingModeNone);
            }
            if tlen > 0 {
                if p.use_outline {
                    bbox.X += p.outline_size / 2.0;
                    bbox.Y += p.outline_size / 2.0;
                    let mut family = std::ptr::null_mut();
                    GdipGetFamily(font, &mut family);
                    r.family = Some(family);
                    let mut path = std::ptr::null_mut();
                    GdipCreatePath(FillModeAlternate, &mut path);
                    r.path = Some(path);
                    let (mut style, mut size) = (0i32, 0f32);
                    GdipGetFontStyle(font, &mut style);
                    GdipGetFontSize(font, &mut size);
                    GdipAddPathString(path, PCWSTR(text.as_ptr()), tlen, family, style, size, &bbox, format);
                    // RenderOutlineText
                    let mut pen = std::ptr::null_mut();
                    GdipCreatePen1(calc_color(p.outline_color, p.outline_opacity), p.outline_size, UnitWorld, &mut pen);
                    r.pen = Some(pen);
                    GdipSetPenLineJoin(pen, LineJoinRound);
                    GdipDrawPath(g, pen, path);
                    GdipFillPath(g, brush as *mut GpBrush, path);
                } else {
                    GdipDrawString(g, PCWSTR(text.as_ptr()), tlen, font, &bbox, format, brush as *const GpBrush);
                }
            }
            // Graphics détruits (dessin terminé) avant de rendre les pixels.
            drop(r);
            Some(TextImage { width: cx as u32, height: cy as u32, bgra: bits })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn journal_et_casse() {
        assert_eq!(main_string("a\nb\nc\nd\n", true, 2), "c\nd\n");
        assert_eq!(main_string("a\nb", false, 1), "a\nb");
        assert_eq!(main_string("seul", true, 3), "seul");
        assert_eq!(transform_text("bonjour le monde", 3), "Bonjour Le Monde");
        assert_eq!(transform_text("École", 1), "ÉCOLE");
        assert_eq!(rgb_to_bgr(0x112233), 0x332211);
    }

    #[cfg(windows)]
    #[test]
    fn texte_dessine_par_gdiplus() {
        let p = TextParams {
            text: "Bonjour\n".into(),
            face: "Arial".into(),
            face_size: 64,
            bold: false,
            italic: false,
            underline: false,
            strikeout: false,
            color: 0xFFFFFF,
            opacity: 100,
            color2: 0xFFFFFF,
            opacity2: 100,
            gradient_dir: 90.0,
            bk_color: 0,
            bk_opacity: 0,
            align: Align::Left,
            valign: VAlign::Top,
            vertical: false,
            antialiasing: true,
            use_outline: false,
            outline_size: 2.0,
            outline_color: 0xFFFFFF,
            outline_opacity: 100,
            use_extents: false,
            old_extents: false,
            wrap: true,
            extents_cx: 100,
            extents_cy: 100,
        };
        let img = render(&p).expect("GDI+");
        // Taille paire, hauteur au moins la taille de police.
        assert_eq!(img.width % 2, 0);
        assert_eq!(img.height % 2, 0);
        assert!(img.height >= 64 && img.width > 150, "{}×{}", img.width, img.height);
        // Des pixels blancs opaques (le texte) et des transparents (le fond).
        let opaque = img.bgra.as_chunks::<4>().0.iter().filter(|px| px[3] == 255 && px[0] == 255).count();
        let clear = img.bgra.as_chunks::<4>().0.iter().filter(|px| px[3] == 0).count();
        assert!(opaque > 100 && clear > 100, "{opaque} {clear}");
        // Contour rouge : des pixels rouges apparaissent.
        let outlined =
            render(&TextParams { use_outline: true, outline_color: 0xFF0000, outline_size: 4.0, ..p.clone() })
                .expect("GDI+");
        let red = outlined.bgra.as_chunks::<4>().0.iter().filter(|px| px[2] > 200 && px[1] < 60 && px[3] > 200).count();
        assert!(red > 50, "{red}");
        // Fond à 50 % : alpha 127 sur tout le cadre.
        let bk = render(&TextParams { bk_color: 0x000000, bk_opacity: 50, ..p }).expect("GDI+");
        assert_eq!(bk.bgra[3], 127);
    }
}
