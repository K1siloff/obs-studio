//! Source « Périphérique de capture vidéo » (`dshow_input`), comme
//! `DShowInput` de `win-dshow.cpp` : activation au démarrage, à chaque
//! changement de réglages et par le bouton « Activer », désactivation
//! quand la source n'est plus montrée si l'option est cochée, et
//! `OnVideoData` / `OnEncodedVideoData` qui disposent les plans de chaque
//! image (ou la décodent) avant la conversion de libobs, et `OnAudioData`
//! / `OnEncodedAudioData` qui envoient le son à la tranche du mixeur.

use obs_data::Data;
use obs_platform::dshow::format as vf;
use obs_platform::dshowcap::{AudioFormat, AudioSample, Capture, VideoSample};
use obs_platform::encode::{AudioCodec, AudioDecoder, VideoCodec, VideoDecoder};
use obs_platform::yuv::{self, ColorSpace, Format, Planes, Range, Trc};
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
    /// Image convertie sur le GPU dans une texture étendue
    /// (`update_async_texrender`) ; `rgba` est alors vide.
    pub extended: Option<Extended>,
}

/// Image d'une texture `GS_RGBA16F` (10 bits, PQ, HLG).
pub struct Extended {
    pub planes: yuv::SemiPlanar,
    pub format: Format,
    pub transfer: yuv::Transfer,
    pub trc: Trc,
    pub params: yuv::Params,
    pub full_range: bool,
    pub flip: bool,
}

impl Extended {
    /// `convert_video_space` : `GS_CS_709_EXTENDED` (PQ, HLG), dessiné sur
    /// la sortie sRGB avec `DrawTonemap` ; sinon `GS_CS_SRGB_16F` et `Draw`.
    pub fn tonemap(&self) -> bool {
        matches!(self.trc, Trc::Pq | Trc::Hlg)
    }
}

/// La conversion de libobs d'une image : RGBA 8 bits sur le processeur,
/// ou plans gardés pour la texture étendue.
#[allow(clippy::too_many_arguments)]
fn make_frame(
    format: Format,
    width: u32,
    height: u32,
    planes: &Planes,
    cs: ColorSpace,
    range: Range,
    trc: Trc,
    flip: bool,
) -> Option<(crate::async_video::Key, Frame)> {
    let params = yuv::parameters_for_format(cs, range, format);
    let full = yuv::resolve_range(format, range) == Range::Full;
    let key = frame_key(format, width, height, full, trc);
    let frame = match yuv::extended_transfer(format, trc) {
        Some(transfer) => Frame {
            width,
            height,
            rgba: Vec::new(),
            straight_alpha: false,
            extended: Some(Extended {
                planes: yuv::semi_planar(format, width, height, planes)?,
                format,
                transfer,
                trc,
                params,
                full_range: full,
                flip,
            }),
        },
        None => Frame {
            width,
            height,
            rgba: yuv::convert(format, width, height, planes, &params, full, flip)?,
            straight_alpha: matches!(format, Format::Bgra | Format::Rgba),
            extended: None,
        },
    };
    Some((key, frame))
}

/// Réglages lus à l'activation (`UpdateVideoConfig`, `GetColorSpace`,
/// `GetColorRange`).
#[derive(Clone, Debug, Default)]
struct Params {
    flip: bool,
    /// `HW_DECODE`
    hw_decode: bool,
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
            hw_decode: s.get_bool("hw_decode"),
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
    /// Images reçues, en attente du rendu (`async_frames`).
    queue: Mutex<crate::async_video::Queue<Arc<Frame>>>,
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
        vf::P010 => Format::P010,
        _ => return None,
    })
}

/// Ce que le rappel garde d'une image à l'autre.
struct Receiver {
    shared: Arc<Shared>,
    /// Source (images internes de « Replay Filter Async »).
    uuid: String,
    /// Dossier des DLL de FFmpeg d'OBS (décodage MJPEG, H.264, HEVC).
    bin: Option<PathBuf>,
    decoder: Option<VideoDecoder>,
    last_rotation: i32,
}

/// Ce qui distingue le cache d'images (`async_texture_changed`).
fn frame_key(format: Format, width: u32, height: u32, full: bool, trc: Trc) -> crate::async_video::Key {
    crate::async_video::Key { width, height, convert: crate::async_video::convert_type(format, full, trc == Trc::Pq) }
}

impl Receiver {
    /// `obs_source_output_video2` : l'image part dans la file, horodatée
    /// en ns (`startTime * 100`).
    fn store(&mut self, start_time: i64, key: crate::async_video::Key, frame: Frame) {
        let ts = (start_time as u64).wrapping_mul(100);
        let frame = Arc::new(frame);
        crate::replay_source::tap_dshow(&self.uuid, ts, &frame, true);
        self.shared.queue.lock().unwrap_or_else(|e| e.into_inner()).push(ts, key, frame);
    }

    /// `OnEncodedVideoData` : décodeur refait si le codec change.
    fn encoded(&mut self, codec: VideoCodec, s: &VideoSample, p: &Params) {
        // Refait si le codec change, ou si le décodage matériel voulu n'est
        // pas celui en place (y compris quand il n'a pas pu être créé).
        if self.decoder.as_ref().is_some_and(|d| d.codec != codec || d.hw() != p.hw_decode) {
            self.decoder = None;
        }
        if self.decoder.is_none() {
            let Some(bin) = &self.bin else {
                log::warn!("Could not initialize video decoder: FFmpeg d'OBS introuvable");
                return;
            };
            match VideoDecoder::open(bin, codec, p.hw_decode) {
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
                // Le transfert vient de l'image (`color_trc`), pas des réglages.
                if let Some((key, f)) = make_frame(format, v.width, v.height, &v.planes, cs, range, v.trc, p.flip) {
                    out = Some((v.pts, key, f));
                }
            })
        });
        if !ok {
            log::warn!("Error decoding video");
            return;
        }
        if let Some((pts, key, f)) = out {
            self.store(pts, key, f);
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
            vf::P010 => Planes { data: [d, at(size * 2), &[]], linesize: [cx * 2, cx * 2, 0] },
            _ => return,
        };
        // `Activate` : transfert d'après l'espace (sRGB, PQ, HLG).
        let cs = p.color_space(s.activated_format);
        if let Some((key, f)) = make_frame(format, cx as u32, cy as u32, &planes, cs, p.range, cs.trc(), flip) {
            self.store(s.start_time, key, f);
        }
    }
}

/// Sources dont l'activation n'a pas de son (`obs_source_audio_active`
/// faux) ; une source absente a le son actif, comme à sa création.
fn audio_inactive() -> std::sync::MutexGuard<'static, std::collections::HashSet<String>> {
    static SET: std::sync::LazyLock<Mutex<std::collections::HashSet<String>>> =
        std::sync::LazyLock::new(Default::default);
    SET.lock().unwrap_or_else(|e| e.into_inner())
}

/// Change à chaque bascule du son actif d'un périphérique.
static AUDIO_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// `obs_source_audio_active` d'une source `dshow_input`.
pub fn audio_active(uuid: &str) -> bool {
    !audio_inactive().contains(uuid)
}

/// Génération du son actif (le mixeur se refait quand elle change).
pub fn audio_generation() -> u64 {
    AUDIO_GENERATION.load(Ordering::Acquire)
}

fn set_audio_active(uuid: &str, active: bool) {
    let changed = if active { audio_inactive().remove(uuid) } else { audio_inactive().insert(uuid.to_owned()) };
    if changed {
        AUDIO_GENERATION.fetch_add(1, Ordering::AcqRel);
    }
}

/// Source supprimée : plus rien à retenir.
pub fn forget_audio(uuid: &str) {
    set_audio_active(uuid, true);
}

/// `convert_speaker_layout` : 1 à 6 ou 8 canaux, sinon inconnu.
fn known_layout(channels: i32) -> bool {
    matches!(channels, 1..=6 | 8)
}

/// Échantillons entrelacés (16 bits ou flottants) en plans flottants,
/// comme libobs les convertit.
fn deinterleave(data: &[u8], format: AudioFormat, channels: usize) -> Vec<Vec<f32>> {
    let bytes = if format == AudioFormat::Wave16bit { 2 } else { 4 };
    let frames = data.len() / (bytes * channels);
    let mut planes = vec![Vec::with_capacity(frames); channels];
    for frame in data.chunks_exact(bytes * channels) {
        for (c, s) in frame.chunks_exact(bytes).enumerate() {
            planes[c].push(if bytes == 2 {
                f32::from(i16::from_le_bytes([s[0], s[1]])) / 32768.0
            } else {
                f32::from_le_bytes([s[0], s[1], s[2], s[3]])
            });
        }
    }
    planes
}

/// Ce que le rappel du son garde d'un paquet à l'autre.
struct AudioReceiver {
    uuid: String,
    bin: Option<PathBuf>,
    /// Créé au premier paquet encodé, jamais refait (comme l'original).
    decoder: Option<AudioDecoder>,
}

impl AudioReceiver {
    fn push(&self, planes: Vec<Vec<f32>>, rate: u32) {
        if let Some(feed) = crate::audio::feed(&self.uuid) {
            feed.push(planes, rate);
        }
    }

    /// `OnEncodedAudioData`
    fn encoded(&mut self, codec: AudioCodec, data: &[u8]) {
        if self.decoder.is_none() {
            let Some(bin) = &self.bin else {
                log::warn!("Could not initialize audio decoder: FFmpeg d'OBS introuvable");
                return;
            };
            match AudioDecoder::open(bin, codec) {
                Ok(d) => self.decoder = Some(d),
                Err(e) => {
                    log::warn!("Could not initialize audio decoder: {e}");
                    return;
                }
            }
        }
        let mut out = Vec::new();
        let ok = self.decoder.as_mut().is_some_and(|d| d.decode(data, |planes, rate| out.push((planes, rate))));
        for (planes, rate) in out {
            self.push(planes, rate);
        }
        if !ok {
            log::warn!("Error decoding audio");
        }
    }

    /// `OnAudioData`
    fn audio(&mut self, s: &AudioSample) {
        match s.format {
            AudioFormat::Aac => self.encoded(AudioCodec::Aac, s.data),
            AudioFormat::Ac3 => self.encoded(AudioCodec::Ac3, s.data),
            AudioFormat::Mpga => self.encoded(AudioCodec::Mp2, s.data),
            AudioFormat::Wave16bit | AudioFormat::WaveFloat if known_layout(s.channels) && s.sample_rate > 0 => {
                let planes = deinterleave(s.data, s.format, s.channels as usize);
                if planes.first().is_some_and(|p| !p.is_empty()) {
                    self.push(planes, s.sample_rate as u32);
                }
            }
            _ => {}
        }
    }
}

/// Une source `dshow_input` : son fil DirectShow, son image et son son.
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
    /// Son actif déjà signalé au mixeur.
    audio_shown: bool,
    /// Image montrée (texture asynchrone) et son numéro.
    current: Option<(u64, Arc<Frame>)>,
    serial: u64,
}

impl Slot {
    pub fn new(uuid: &str, bin: Option<PathBuf>) -> Self {
        let shared = Arc::new(Shared::default());
        let mut a = AudioReceiver { uuid: uuid.to_owned(), bin: bin.clone(), decoder: None };
        let mut r = Receiver { shared: shared.clone(), uuid: uuid.to_owned(), bin, decoder: None, last_rotation: 0 };
        let sh = shared.clone();
        let capture = Capture::new(
            Box::new(move |s| match s {
                Some(s) => r.video(s),
                // `obs_source_output_video2(source, NULL)`
                None => sh.queue.lock().unwrap_or_else(|e| e.into_inner()).clear(),
            }),
            Box::new(move |s| a.audio(s)),
        );
        Self {
            capture,
            shared,
            settings: None,
            active: false,
            showing: false,
            tex: None,
            seen: 0,
            audio_shown: true,
            current: None,
            serial: 0,
        }
    }

    /// `async_tick` : l'image à montrer à ce rendu (`sys_time` en ns) ;
    /// plus rien quand la source a cessé d'envoyer (`async_active`).
    pub fn tick(&mut self, sys_time: u64) {
        // `OnReactivate` : le signal HDR de la carte a changé.
        if self.capture.take_reactivate()
            && let Some(s) = self.settings.clone()
        {
            self.set_active(true, &s);
        }
        let unbuffered = self.capture.unbuffered();
        let mut q = self.shared.queue.lock().unwrap_or_else(|e| e.into_inner());
        if !q.active() {
            self.current = None;
            return;
        }
        if let Some(f) = q.tick(sys_time, unbuffered) {
            self.serial += 1;
            self.current = Some((self.serial, f));
        }
    }

    /// Une image comme si le périphérique l'avait livrée (tests).
    #[cfg(test)]
    pub(crate) fn feed(&self, s: &VideoSample) {
        Receiver { shared: self.shared.clone(), bin: None, decoder: None, last_rotation: 0, uuid: String::new() }
            .video(s);
    }

    /// `QueueActivate` : réglages relus à l'activation.
    fn queue_activate(&self, s: &Data) {
        *self.shared.params.lock().unwrap_or_else(|e| e.into_inner()) = Params::of(s);
        let s = s.clone();
        let rate = crate::audio::output_rate() as i32;
        self.capture.activate(Box::new(move |devs| crate::props::dshow_activation(&s, devs, rate)));
    }

    /// `QueueAction(ConfigVideo / ConfigCrossbar1)`
    pub fn open_dialog(&self, dialog: obs_platform::dshowcap::Dialog) {
        self.capture.open_dialog(dialog);
    }

    /// Reporte au mixeur le son actif du périphérique s'il a changé.
    pub fn follow_audio(&mut self, uuid: &str) {
        let a = self.capture.audio_active();
        if a != self.audio_shown {
            self.audio_shown = a;
            set_audio_active(uuid, a);
        }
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

    /// Image montrée et son numéro.
    pub fn frame(&self) -> Option<(u64, Arc<Frame>)> {
        self.current.clone()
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

    /// `OnAudioData` : échantillons entrelacés convertis et envoyés à la
    /// voie de la source ; disposition inconnue ou format inconnu ignorés.
    #[test]
    fn son_vers_la_tranche() {
        let data: Vec<u8> = [16384i16, -32768, 0, 32767].iter().flat_map(|v| v.to_le_bytes()).collect();
        assert_eq!(deinterleave(&data, AudioFormat::Wave16bit, 2), vec![vec![0.5, 0.0], vec![-1.0, 32767.0 / 32768.0]]);
        let f: Vec<u8> = [0.25f32, -0.5].iter().flat_map(|v| v.to_le_bytes()).collect();
        assert_eq!(deinterleave(&f, AudioFormat::WaveFloat, 1), vec![vec![0.25, -0.5]]);
        assert!(known_layout(8) && !known_layout(7) && !known_layout(0));

        let uuid = "dshow-son-essai";
        let _feed = crate::audio::private_feed(uuid, 2);
        let mut a = AudioReceiver { uuid: uuid.into(), bin: None, decoder: None };
        let sample =
            |data, format, channels, sample_rate| AudioSample { data, format, channels, sample_rate, start_time: 0 };
        a.audio(&sample(&data, AudioFormat::Wave16bit, 2, 44100));
        assert_eq!(crate::audio::feed_format(uuid), Some((44100, 2)));
        a.audio(&sample(&f, AudioFormat::WaveFloat, 1, 48000));
        assert_eq!(crate::audio::feed_format(uuid), Some((48000, 1)));
        // Sept canaux, format inconnu : rien ne part.
        let seven = vec![0u8; 7 * 2 * 4];
        a.audio(&sample(&seven, AudioFormat::Wave16bit, 7, 44100));
        a.audio(&sample(&data, AudioFormat::Unknown, 2, 22050));
        assert_eq!(crate::audio::feed_format(uuid), Some((48000, 1)));
        // Sans FFmpeg d'OBS, l'AAC n'ouvre pas de décodeur.
        a.audio(&sample(&data, AudioFormat::Aac, 2, 48000));
        assert!(a.decoder.is_none());
    }

    /// P010 : plans gardés pour la texture étendue (PQ par défaut, matrice
    /// 10 bits) ; NV12 en 709 en RGBA, en 2100 PQ en texture étendue.
    #[test]
    fn images_etendues() {
        let (w, h) = (4u32, 2u32);
        let size = (w * h) as usize;
        let data = vec![0u8; size * 3];
        let planes = Planes { data: [&data, &data[size * 2..], &[]], linesize: [8, 8, 0] };
        let cs = Params::default().color_space(vf::P010);
        let (key, f) = make_frame(Format::P010, w, h, &planes, cs, Range::Default, cs.trc(), false).unwrap();
        let x = f.extended.as_ref().unwrap();
        assert!(
            f.rgba.is_empty() && x.tonemap() && x.planes.depth == yuv::Depth::P010 && x.transfer == yuv::Transfer::Pq
        );
        assert_eq!(key.convert, crate::async_video::Convert::P010);
        assert_eq!(x.params, yuv::parameters_for_bpc(ColorSpace::Pq2100, Range::Partial, 10));
        assert!(!x.full_range);
        // P010 en 709 : sRGB linéarisé, sans mappage tonal.
        let (_, f) =
            make_frame(Format::P010, w, h, &planes, ColorSpace::Bt709, Range::Default, Trc::Srgb, true).unwrap();
        let x = f.extended.unwrap();
        assert!(!x.tonemap() && x.flip && x.transfer == yuv::Transfer::Srgb);
        let nv = vec![128u8; size * 3 / 2];
        let planes = Planes { data: [&nv, &nv[size..], &[]], linesize: [4, 4, 0] };
        let (_, f) =
            make_frame(Format::Nv12, w, h, &planes, ColorSpace::Bt709, Range::Default, Trc::Srgb, false).unwrap();
        assert!(f.extended.is_none() && f.rgba.len() == size * 4);
        let (key, f) =
            make_frame(Format::Nv12, w, h, &planes, ColorSpace::Pq2100, Range::Default, Trc::Pq, false).unwrap();
        assert_eq!(f.extended.unwrap().transfer, yuv::Transfer::Pq);
        assert_eq!(key.convert, crate::async_video::Convert::Nv12);
    }

    /// Son actif : vrai par défaut, la bascule change la génération.
    #[test]
    fn son_actif_du_mixeur() {
        let uuid = "dshow-actif-essai";
        assert!(audio_active(uuid));
        let g = audio_generation();
        set_audio_active(uuid, false);
        assert!(!audio_active(uuid));
        assert!(audio_generation() > g);
        let g = audio_generation();
        set_audio_active(uuid, false);
        assert_eq!(audio_generation(), g);
        forget_audio(uuid);
        assert!(audio_active(uuid));
    }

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
