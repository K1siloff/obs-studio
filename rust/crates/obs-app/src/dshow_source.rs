//! Source « Périphérique de capture vidéo » (`dshow_input`), comme
//! `DShowInput` de `win-dshow.cpp` : activation au démarrage, à chaque
//! changement de réglages et par le bouton « Activer », désactivation
//! quand la source n'est plus montrée si l'option est cochée, et
//! `OnVideoData` / `OnEncodedVideoData` qui disposent les plans de chaque
//! image (ou la décodent) avant la conversion de libobs.

use obs_data::Data;
use obs_platform::dshow::format as vf;
use obs_platform::dshowcap::{Capture, VideoSample};
use obs_platform::encode::{VideoCodec, VideoDecoder};
use obs_platform::yuv::{self, ColorSpace, Format, Planes, Range};
use std::path::PathBuf;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex};

const DEACTIVATE_WNS: &str = "deactivate_when_not_showing";

/// Image convertie, prête à envoyer au moteur.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Alpha droit (ARGB) : prémultiplié à l'envoi
    /// (`OBS_SOURCE_FRAME_LINEAR_ALPHA`).
    pub straight_alpha: bool,
}

/// Réglages lus à l'activation (`UpdateVideoConfig`, `GetColorSpace`,
/// `GetColorRange`).
#[derive(Clone, Debug, Default)]
struct Params {
    flip: bool,
    autorotation: bool,
    color_space: String,
    range: Range,
}

impl Params {
    fn of(s: &Data) -> Self {
        let range = match s.get_string("color_range").to_ascii_lowercase().as_str() {
            "full" => Range::Full,
            "partial" => Range::Partial,
            _ => Range::Default,
        };
        Self {
            flip: s.get_bool("flip_vertically"),
            autorotation: s.get_bool("autorotation"),
            color_space: s.get_string("color_space").to_ascii_lowercase(),
            range,
        }
    }

    /// `GetColorSpace`
    fn color_space(&self, format: i64) -> ColorSpace {
        match self.color_space.as_str() {
            "709" => ColorSpace::Bt709,
            "601" => ColorSpace::Bt601,
            "2100pq" => ColorSpace::Pq2100,
            "2100hlg" => ColorSpace::Hlg2100,
            _ if format == vf::P010 => ColorSpace::Pq2100,
            _ => ColorSpace::Default,
        }
    }
}

/// État partagé avec le fil du périphérique.
#[derive(Default)]
pub struct Shared {
    frame: Mutex<Option<(u64, Arc<Frame>)>>,
    /// `obs_source_set_async_rotation`
    rotation: AtomicI32,
    params: Mutex<Params>,
}

/// `ConvertVideoFormat` (formats sans conversion : `None`).
fn convert_video_format(format: i64) -> Option<Format> {
    Some(match format {
        vf::ARGB => Format::Bgra,
        vf::XRGB => Format::Bgrx,
        vf::I420 | vf::YV12 => Format::I420,
        vf::NV12 => Format::Nv12,
        vf::Y800 => Format::Y800,
        vf::YVYU => Format::Yvyu,
        vf::YUY2 => Format::Yuy2,
        vf::UYVY | vf::HDYC => Format::Uyvy,
        _ => return None,
    })
}

/// Ce que le rappel garde d'une image à l'autre.
struct Receiver {
    shared: Arc<Shared>,
    /// Dossier des DLL de FFmpeg d'OBS (décodage MJPEG, H.264, HEVC).
    bin: Option<PathBuf>,
    decoder: Option<VideoDecoder>,
    last_rotation: i32,
    serial: u64,
}

impl Receiver {
    fn store(&mut self, width: u32, height: u32, rgba: Vec<u8>, straight_alpha: bool) {
        self.serial += 1;
        let f = Arc::new(Frame { width, height, rgba, straight_alpha });
        *self.shared.frame.lock().unwrap_or_else(|e| e.into_inner()) = Some((self.serial, f));
    }

    /// `OnEncodedVideoData` : décodeur refait si le codec change.
    fn encoded(&mut self, codec: VideoCodec, s: &VideoSample, p: &Params) {
        if self.decoder.as_ref().is_some_and(|d| d.codec != codec) {
            self.decoder = None;
        }
        if self.decoder.is_none() {
            let Some(bin) = &self.bin else {
                log::warn!("Could not initialize video decoder: FFmpeg d'OBS introuvable");
                return;
            };
            match VideoDecoder::open(bin, codec) {
                Ok(d) => self.decoder = Some(d),
                Err(e) => {
                    log::warn!("Could not initialize video decoder: {e}");
                    return;
                }
            }
        }
        let cs = p.color_space(s.activated_format);
        let mut out = None;
        let ok = self.decoder.as_mut().is_some_and(|d| {
            d.decode(s.data, s.start_time, |v| {
                let Some(format) = v.format else { return };
                // `ffmpeg_decode_video` : plage et espace de l'image par défaut.
                let range = match p.range {
                    Range::Default if v.full_range => Range::Full,
                    Range::Default => Range::Partial,
                    r => r,
                };
                let cs = if cs == ColorSpace::Default { v.color_space } else { cs };
                let params = yuv::parameters(cs, range);
                let full = yuv::resolve_range(format, range) == Range::Full;
                if let Some(rgba) = yuv::convert(format, v.width, v.height, &v.planes, &params, full, p.flip) {
                    out = Some((v.width, v.height, rgba, matches!(format, Format::Bgra | Format::Rgba)));
                }
            })
        });
        if !ok {
            log::warn!("Error decoding video");
            return;
        }
        if let Some((w, h, rgba, a)) = out {
            self.store(w, h, rgba, a);
        }
    }

    /// `OnVideoData`
    fn video(&mut self, s: &VideoSample) {
        let p = self.shared.params.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if p.autorotation && s.rotation != self.last_rotation {
            self.last_rotation = s.rotation;
            self.shared.rotation.store(s.rotation, Ordering::Release);
        }
        let codec = match s.activated_format {
            vf::H264 => Some(VideoCodec::H264),
            vf::HEVC => Some(VideoCodec::Hevc),
            vf::MJPEG => Some(VideoCodec::Mjpeg),
            _ => None,
        };
        if let Some(c) = codec {
            self.encoded(c, s, &p);
            return;
        }
        let (cx, cy) = (s.cx.max(0) as usize, s.cy_abs.max(0) as usize);
        let Some(format) = convert_video_format(s.format) else { return };
        // Les DIB RGB vont de bas en haut, les YUV de haut en bas.
        let mut flip = p.flip;
        if matches!(s.format, vf::XRGB | vf::ARGB) && !s.cy_flip {
            flip = !flip;
        }
        let d = s.data;
        let at = |o: usize| d.get(o..).unwrap_or(&[]);
        let size = cx * cy;
        let planes = match s.activated_format {
            vf::XRGB | vf::ARGB => Planes { data: [d, &[], &[]], linesize: [cx * 4, 0, 0] },
            vf::YVYU | vf::YUY2 | vf::HDYC | vf::UYVY => Planes { data: [d, &[], &[]], linesize: [cx * 2, 0, 0] },
            vf::I420 => Planes { data: [d, at(size), at(size + size / 4)], linesize: [cx, cx / 2, cx / 2] },
            vf::YV12 => Planes { data: [d, at(size + size / 4), at(size)], linesize: [cx, cx / 2, cx / 2] },
            vf::NV12 => Planes { data: [d, at(size), &[]], linesize: [cx, cx, 0] },
            vf::Y800 => Planes { data: [d, &[], &[]], linesize: [cx, 0, 0] },
            _ => return,
        };
        let range = p.range;
        let params = yuv::parameters(p.color_space(s.activated_format), range);
        let full = yuv::resolve_range(format, range) == Range::Full;
        if let Some(rgba) = yuv::convert(format, cx as u32, cy as u32, &planes, &params, full, flip) {
            self.store(cx as u32, cy as u32, rgba, format == Format::Bgra);
        }
    }
}

/// Une source `dshow_input` : son fil DirectShow et son image.
pub struct Slot {
    capture: Capture,
    shared: Arc<Shared>,
    pub settings: Option<Data>,
    /// `DShowInput::active`
    active: bool,
    showing: bool,
    /// Texture envoyée (identifiant, image).
    pub tex: Option<(obs_video::TexId, u64)>,
    /// Dernière image d'interface où elle a été rendue.
    pub seen: u64,
}

impl Slot {
    pub fn new(bin: Option<PathBuf>) -> Self {
        let shared = Arc::new(Shared::default());
        let mut r = Receiver { shared: shared.clone(), bin, decoder: None, last_rotation: 0, serial: 0 };
        let sh = shared.clone();
        let capture = Capture::new(Box::new(move |s| match s {
            Some(s) => r.video(s),
            // `obs_source_output_video2(source, NULL)`
            None => *sh.frame.lock().unwrap_or_else(|e| e.into_inner()) = None,
        }));
        Self { capture, shared, settings: None, active: false, showing: false, tex: None, seen: 0 }
    }

    /// `QueueActivate` : réglages relus à l'activation.
    fn queue_activate(&self, s: &Data) {
        *self.shared.params.lock().unwrap_or_else(|e| e.into_inner()) = Params::of(s);
        let s = s.clone();
        self.capture.activate(Box::new(move |devs| crate::props::dshow_video_config(&s, devs)));
    }

    /// `SetActive`
    fn set_active(&mut self, active: bool, s: &Data) {
        if active {
            self.queue_activate(s);
        } else {
            self.capture.deactivate();
        }
        self.active = active;
    }

    /// Création (`DShowInput`) puis chaque changement de réglages :
    /// « active » basculé (`SetActive`), sinon `UpdateDShowInput`.
    pub fn update(&mut self, s: &Data, showing: bool) {
        let Some(prev) = self.settings.replace(s.clone()) else {
            if s.get_bool("active") {
                if !s.get_bool(DEACTIVATE_WNS) || showing {
                    self.queue_activate(s);
                }
                self.active = true;
            }
            self.showing = showing;
            return;
        };
        if prev.get_bool("active") != s.get_bool("active") {
            self.set_active(s.get_bool("active"), s);
        } else if self.active {
            self.queue_activate(s);
        }
    }

    /// `ShowDShowInput` / `HideDShowInput`
    pub fn set_showing(&mut self, showing: bool) {
        if showing == self.showing {
            return;
        }
        self.showing = showing;
        let Some(s) = self.settings.clone() else { return };
        if s.get_bool(DEACTIVATE_WNS) && self.active {
            if showing {
                self.queue_activate(&s);
            } else {
                self.capture.deactivate();
            }
        }
    }

    /// Dernière image et son numéro.
    pub fn frame(&self) -> Option<(u64, Arc<Frame>)> {
        self.shared.frame.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Rotation de l'image en degrés (`async_rotation`).
    pub fn rotation(&self) -> i32 {
        self.shared.rotation.load(Ordering::Acquire)
    }

    /// Issue de la dernière activation (tests, journal).
    #[cfg(test)]
    pub fn outcome(&self) -> Option<obs_platform::dshowcap::Outcome> {
        self.capture.outcome()
    }
}

/// `rotate_async_video` : translation puis rotation de l'image.
pub fn async_rotation(rotation: i32, width: f32, height: f32) -> obs_scene::Affine2 {
    let (tx, ty) = match rotation {
        90 => (0.0, width),
        270 | -90 => (height, 0.0),
        180 => (width, height),
        _ => (0.0, 0.0),
    };
    let r = (rotation as f32).to_radians();
    let (sin, cos) = r.sin_cos();
    obs_scene::Affine2 { a: cos, b: -sin, c: sin, d: cos, tx, ty }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_des_images() {
        let r = async_rotation(90, 640.0, 480.0);
        let p = |x, y| {
            let (a, b) = r.apply(x, y);
            (a.round(), b.round())
        };
        // Le bord haut devient le bord gauche, de bas en haut.
        assert_eq!(p(0.0, 0.0), (0.0, 640.0));
        assert_eq!(p(640.0, 0.0), (0.0, 0.0));
        assert_eq!(p(640.0, 480.0), (480.0, 0.0));
        let r = async_rotation(180, 640.0, 480.0);
        let (a, b) = r.apply(0.0, 0.0);
        assert_eq!((a.round(), b.round()), (640.0, 480.0));
        let r = async_rotation(270, 640.0, 480.0);
        let (a, b) = r.apply(0.0, 0.0);
        assert_eq!((a.round(), b.round()), (480.0, 0.0));
        assert_eq!(async_rotation(0, 1.0, 1.0), obs_scene::Affine2::IDENTITY);
    }

    #[test]
    fn espace_et_plage_des_reglages() {
        let mut s = Data::new();
        s.set_string("color_space", "601");
        s.set_string("color_range", "Full");
        let p = Params::of(&s);
        assert_eq!((p.color_space(vf::NV12), p.range), (ColorSpace::Bt601, Range::Full));
        s.set_string("color_space", "default");
        s.set_string("color_range", "default");
        let p = Params::of(&s);
        assert_eq!((p.color_space(vf::P010), p.color_space(vf::YUY2)), (ColorSpace::Pq2100, ColorSpace::Default));
        assert_eq!(p.range, Range::Default);
        assert_eq!(convert_video_format(vf::RGB24), None);
        assert_eq!(convert_video_format(vf::HDYC), Some(Format::Uyvy));
    }
}
