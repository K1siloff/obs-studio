//! Propriétés du « Périphérique de capture vidéo » (`dshow_input`), comme
//! `GetDShowProperties` de `win-dshow.cpp` : liste des périphériques,
//! résolutions et fréquences proposées d'après leurs capacités réelles, et
//! tous les rappels qui les recalculent.
//!
//! Les boutons « Activer », « Configurer la vidéo » et « Réglages des
//! entrées » agissent sur la source en marche : la fenêtre les renvoie à
//! l'application (`App::property_button`).

use obs_data::Data;
use obs_platform::dshow::{AudioDevice, VideoCap, VideoDevice, format as vf};
use obs_platform::dshowcap::{Activation, AudioMode, AudioRequest, Buffering};
use obs_properties::{ComboFormat, ComboType, ListValue, Properties, PropertyContainer};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const VIDEO_DEVICE_ID: &str = "video_device_id";
const RES_TYPE: &str = "res_type";
const RESOLUTION: &str = "resolution";
const FRAME_INTERVAL: &str = "frame_interval";
const VIDEO_FORMAT: &str = "video_format";
const LAST_VIDEO_DEV_ID: &str = "last_video_device_id";
const LAST_RESOLUTION: &str = "last_resolution";
const USE_CUSTOM_AUDIO: &str = "use_custom_audio_device";
const AUDIO_DEVICE_ID: &str = "audio_device_id";
const AUDIO_OUTPUT_MODE: &str = "audio_output_mode";

pub const FPS_HIGHEST: i64 = 0;
pub const FPS_MATCHING: i64 = -1;
const DEVICE_INTERVAL_DIFF_LIMIT: i64 = 20;
const RES_PREFERRED: i64 = 0;
const RES_CUSTOM: i64 = 1;

const TEXT_FPS_MATCHING: &str = "Identique à la sortie";
const TEXT_FPS_HIGHEST: &str = "Débit d'images maximal";

/// `validFPSFormats`
const FPS_FORMATS: [(&str, i64); 23] = [
    ("360", 10_000_000 / 360),
    ("240", 10_000_000 / 240),
    ("144", 10_000_000 / 144),
    ("120", 10_000_000 / 120),
    ("119.88 NTSC", 1001 * 10_000_000 / 120_000),
    ("100", 10_000_000 / 100),
    ("60", 10_000_000 / 60),
    ("59.94 NTSC", 1001 * 10_000_000 / 60_000),
    ("50", 10_000_000 / 50),
    ("48 film", 1001 * 10_000_000 / 48_000),
    ("40", 10_000_000 / 40),
    ("30", 10_000_000 / 30),
    ("29.97 NTSC", 1001 * 10_000_000 / 30_000),
    ("25", 10_000_000 / 25),
    ("24 film", 1001 * 10_000_000 / 24_000),
    ("20", 10_000_000 / 20),
    ("15", 10_000_000 / 15),
    ("10", 10_000_000 / 10),
    ("5", 10_000_000 / 5),
    ("4", 10_000_000 / 4),
    ("3", 10_000_000 / 3),
    ("2", 10_000_000 / 2),
    ("1", 10_000_000),
];

/// `videoFormatNames` (OBS est compilé avec `ENABLE_HEVC`).
const FORMAT_NAMES: [(i64, &str); 15] = [
    (vf::ANY, "Tous"),
    (vf::ARGB, "ARGB"),
    (vf::XRGB, "XRGB"),
    (vf::I420, "I420"),
    (vf::NV12, "NV12"),
    (vf::YV12, "YV12"),
    (vf::Y800, "Y800"),
    (vf::P010, "P010"),
    (vf::YVYU, "YVYU"),
    (vf::YUY2, "YUY2"),
    (vf::UYVY, "UYVY"),
    (vf::HDYC, "HDYC"),
    (vf::MJPEG, "MJPEG"),
    (vf::H264, "H264"),
    (vf::HEVC, "HEVC"),
];

/// Intervalle d'une image de la sortie (`GetOBSFPS`), 30 i/s tant qu'aucun
/// profil n'est lu.
static OBS_INTERVAL: AtomicI64 = AtomicI64::new(10_000_000 / 30);

/// À appeler avec la fréquence du profil (`obs_get_video_info`).
pub fn set_obs_fps(num: u32, den: u32) {
    if num > 0 {
        OBS_INTERVAL.store(i64::from(den) * 10_000_000 / i64::from(num), Ordering::Relaxed);
    }
}

fn obs_interval() -> i64 {
    OBS_INTERVAL.load(Ordering::Relaxed)
}

// ------------------------------------------------------------ périphériques

/// Périphériques vus par DirectShow (`PropertiesData`).
#[derive(Debug, Default)]
pub struct Devices {
    pub video: Vec<VideoDevice>,
    pub audio: Vec<AudioDevice>,
}

impl Devices {
    /// `PropertiesData::GetDevice`
    fn get(&self, encoded_id: &str) -> Option<&VideoDevice> {
        let (name, path) = decode_id(encoded_id).unwrap_or_default();
        self.video.iter().find(|d| d.name == name && d.path == path)
    }
}

struct Cache {
    at: Instant,
    devices: Arc<Devices>,
    busy: bool,
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

/// Les périphériques : relus à la première demande (comme OBS à chaque
/// ouverture), puis en arrière-plan toutes les cinq secondes pour suivre un
/// branchement sans figer la fenêtre (l'énumération prend ~0,4 s).
pub fn devices() -> Arc<Devices> {
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    match c.as_mut() {
        None => {
            let d = Arc::new(Devices {
                video: obs_platform::dshow::video_devices(),
                audio: obs_platform::dshow::audio_devices(),
            });
            *c = Some(Cache { at: Instant::now(), devices: d.clone(), busy: false });
            d
        }
        Some(cache) => {
            if !cache.busy && cache.at.elapsed() > Duration::from_secs(5) {
                cache.busy = true;
                std::thread::spawn(|| {
                    let d = Devices {
                        video: obs_platform::dshow::video_devices(),
                        audio: obs_platform::dshow::audio_devices(),
                    };
                    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(c) = c.as_mut() {
                        c.devices = Arc::new(d);
                        c.at = Instant::now();
                        c.busy = false;
                    }
                });
            }
            cache.devices.clone()
        }
    }
}

/// `encode_dstr`
fn encode(s: &str) -> String {
    s.replace('#', "#22").replace(':', "#3A")
}

/// `decode_dstr`
fn decode(s: &str) -> String {
    s.replace("#3A", ":").replace("#22", "#")
}

/// Identifiant `nom:chemin` d'un périphérique (`AddDevice`).
pub fn device_id(name: &str, path: &str) -> String {
    format!("{}:{}", encode(name), encode(path))
}

/// `DecodeDeviceDStr`
fn decode_id(id: &str) -> Option<(String, String)> {
    let (name, path) = id.split_once(':')?;
    Some((decode(name), decode(path)))
}

// ------------------------------------------------------------ capacités

fn between<T: PartialOrd>(lower: T, value: T, upper: T) -> bool {
    value >= lower && value <= upper
}

/// `ResolutionAvailable(const VideoInfo &, …)`
fn resolution_ok(c: &VideoCap, cx: i32, cy: i32) -> bool {
    between(c.min_cx, cx, c.max_cx) && between(c.min_cy, cy, c.max_cy)
}

/// `FrameRateAvailable`
fn frame_rate_ok(c: &VideoCap, interval: i64) -> bool {
    interval == FPS_HIGHEST
        || interval == FPS_MATCHING
        || between(c.min_interval - DEVICE_INTERVAL_DIFF_LIMIT, interval, c.max_interval + DEVICE_INTERVAL_DIFF_LIMIT)
}

/// `FrameRateInterval`
fn frame_rate_interval(c: &VideoCap, desired: i64) -> i64 {
    if desired < c.min_interval { c.min_interval } else { desired.min(c.max_interval) }
}

/// `FormatMatches`
fn format_matches(left: i64, right: i64) -> bool {
    left == vf::ANY || right == vf::ANY || left == right
}

/// `CapsMatch(const VideoDevice &, …)` : chaque capacité passe par le test
/// (pas d'arrêt anticipé, les effets de bord de chaque test comptent).
fn caps_match(dev: &VideoDevice, mut f: impl FnMut(&VideoCap) -> bool) -> bool {
    let mut any = false;
    for c in &dev.caps {
        if f(c) {
            any = true;
        }
    }
    any
}

fn device_resolution_ok(dev: &VideoDevice, cx: i32, cy: i32) -> bool {
    caps_match(dev, |c| resolution_ok(c, cx, cy))
}

/// Un entier lu comme `%d` : blancs, signe, chiffres.
fn scan_int(s: &str) -> Option<(i32, &str)> {
    let t = s.trim_start();
    let (neg, digits) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let end = digits.bytes().position(|b| !b.is_ascii_digit()).unwrap_or(digits.len());
    if end == 0 {
        return None;
    }
    let v = digits[..end].bytes().fold(0i64, |a, b| (a * 10 + i64::from(b - b'0')).min(i64::from(u32::MAX)));
    let v = if neg { -v } else { v };
    Some((v as i32, &digits[end..]))
}

/// `sscanf(res, "%dx%d", &cx, &cy)` : ce qui a été lu, même en partie
/// (le C garde `cx` si seul `cy` manque).
fn scan_res(res: &str) -> (Option<i32>, Option<i32>) {
    let Some((cx, rest)) = scan_int(res) else { return (None, None) };
    let Some(rest) = rest.strip_prefix('x') else { return (Some(cx), None) };
    (Some(cx), scan_int(rest).map(|(cy, _)| cy))
}

/// `ConvertRes`
pub fn convert_res(res: &str) -> Option<(i32, i32)> {
    match scan_res(res) {
        (Some(cx), Some(cy)) => Some((cx, cy)),
        _ => None,
    }
}

/// `DetermineResolution` : `Err` porte les dernières valeurs lues, que
/// `VideoFormatChanged` réutilise comme le C.
fn determine_resolution(s: &Data, dev: &VideoDevice) -> Result<(i32, i32), (i32, i32)> {
    let (mut cx, mut cy) = (0, 0);
    let mut try_res = |res: &str| {
        let (x, y) = scan_res(res);
        if let Some(x) = x {
            cx = x;
        }
        if let Some(y) = y {
            cy = y;
        }
        x.is_some() && y.is_some() && device_resolution_ok(dev, cx, cy)
    };
    if s.has_autoselect_value(RESOLUTION) && try_res(s.get_autoselect_string(RESOLUTION)) {
        return Ok((cx, cy));
    }
    if try_res(s.get_string(RESOLUTION)) || try_res(s.get_string(LAST_RESOLUTION)) {
        return Ok((cx, cy));
    }
    Err((cx, cy))
}

/// `UpdateAudioConfig` : ce qu'il faut demander au périphérique audio,
/// d'après les réglages et le son du périphérique vidéo retenu
/// (`deviceHasAudio`, `deviceHasSeparateAudioFilter`).
fn audio_request(s: &Data, dev: &VideoDevice, sample_rate: i32) -> AudioRequest {
    let custom = if s.get_bool(USE_CUSTOM_AUDIO) {
        let Some(id) = decode_id(s.get_string(AUDIO_DEVICE_ID)) else { return AudioRequest::BadDeviceId };
        Some(id)
    } else if !dev.audio_attached {
        return AudioRequest::NoAudio;
    } else {
        None
    };
    AudioRequest::Setup {
        custom,
        separate: dev.separate_audio_filter,
        mode: AudioMode::from_setting(s.get_int(AUDIO_OUTPUT_MODE)),
        sample_rate,
    }
}

/// `UpdateVideoConfig` puis la demande de `UpdateAudioConfig`, sur la
/// liste fraîche des périphériques ; `None` si l'identifiant ne se lit
/// pas, si le périphérique manque ou si aucun format ne convient.
pub fn activation(s: &Data, devices: &[VideoDevice], sample_rate: i32) -> Option<Activation> {
    let Some((name, path)) = decode_id(s.get_string(VIDEO_DEVICE_ID)) else {
        log::warn!("DecodeDeviceId failed");
        return None;
    };
    let Some(dev) = devices.iter().find(|d| d.name == name && d.path == path) else {
        log::warn!("data.GetDevice failed");
        return None;
    };
    let res_type = s.get_int(RES_TYPE);
    let (mut cx, mut cy, mut interval, mut format) = (0, 0, 0i64, vf::ANY);
    if res_type == RES_CUSTOM {
        let res = s.get_string(RESOLUTION);
        let Some((x, y)) = (!res.is_empty()).then(|| convert_res(res)).flatten() else {
            log::warn!("ResolutionValid failed");
            return None;
        };
        (cx, cy) = (x, y);
        interval = if s.has_autoselect_value(FRAME_INTERVAL) {
            s.get_autoselect_int(FRAME_INTERVAL)
        } else {
            s.get_int(FRAME_INTERVAL)
        };
        if interval == FPS_MATCHING {
            interval = obs_interval();
        }
        format = s.get_int(VIDEO_FORMAT);
        let mut best = i64::MAX;
        let mut format_match = false;
        // `CapsMatch(dev, ResolutionMatcher, VideoFormatMatcher,
        // ClosestFrameRateSelector, FrameRateMatcher)` : chaque test
        // n'est fait que si les précédents passent.
        let caps = caps_match(dev, |c| {
            if !resolution_ok(c, cx, cy) {
                return false;
            }
            let m = format_matches(format, c.format);
            format_match = format_match || m;
            if !m {
                return false;
            }
            let current = frame_rate_interval(c, interval);
            if (interval - best).unsigned_abs() > (interval - current).unsigned_abs() {
                best = current;
            }
            frame_rate_ok(c, interval)
        });
        if !caps && !format_match {
            log::warn!("Video format match failed");
            return None;
        }
        interval = best;
    }
    let video = obs_platform::dshowcap::VideoConfig {
        name,
        path,
        use_default_config: res_type == RES_PREFERRED,
        cx,
        cy_abs: cy.abs(),
        cy_flip: cy < 0,
        frame_interval: interval,
        internal_format: format,
        format,
    };
    Some(Activation {
        video,
        audio: audio_request(s, dev, sample_rate),
        buffering: Buffering::from_setting(s.get_int("buffering")),
    })
}

/// `InsertResolution`
fn insert_resolution(list: &mut Vec<(i32, i32)>, cx: i32, cy: i32) {
    let mut best_cy = 0;
    let mut idx = 0;
    while idx < list.len() {
        let (rx, ry) = list[idx];
        if rx > cx {
            break;
        }
        if rx == cx {
            if ry == cy {
                return;
            }
            if best_cy == 0 {
                best_cy = ry;
            } else if ry > best_cy {
                break;
            }
        }
        idx += 1;
    }
    list.insert(idx, (cx, cy));
}

/// `GetFPSName`
fn fps_name(interval: i64) -> String {
    match interval {
        FPS_MATCHING => TEXT_FPS_MATCHING.to_owned(),
        FPS_HIGHEST => TEXT_FPS_HIGHEST.to_owned(),
        i => match FPS_FORMATS.iter().find(|f| f.1 == i) {
            Some(f) => f.0.to_owned(),
            // `std::to_string(double)` : six décimales.
            None => format!("{:.6}", 10_000_000.0 / i as f64),
        },
    }
}

/// `GetVideoFormatName`
fn format_name(format: i64) -> String {
    match FORMAT_NAMES.iter().find(|f| f.0 == format) {
        Some(f) => f.1.to_owned(),
        None => format!("Inconnu ({format})"),
    }
}

fn list_item_name(props: &Properties, key: &str, i: usize) -> String {
    props
        .get(key)
        .and_then(|p| p.list())
        .and_then(|d| d.items.get(i))
        .and_then(|it| it.name.as_deref())
        .unwrap_or("")
        .to_owned()
}

fn list_item_int(props: &Properties, key: &str, i: usize) -> Option<i64> {
    match props.get(key).and_then(|p| p.list()).and_then(|d| d.items.get(i)).map(|it| &it.value) {
        Some(ListValue::Int(v)) => Some(*v),
        _ => None,
    }
}

fn list_count(props: &Properties, key: &str) -> usize {
    props.get(key).map_or(0, |p| p.list_item_count())
}

/// Ajoute un élément, grisé ou non.
fn add_int(props: &mut Properties, key: &str, name: &str, value: i64, disabled: bool) {
    if let Some(p) = props.get_mut(key)
        && let Some(i) = p.list_add_int(name, value)
    {
        p.list_item_disable(i, disabled);
    }
}

fn clear(props: &mut Properties, key: &str) {
    if let Some(p) = props.get_mut(key) {
        p.list_clear();
    }
}

/// `UpdateFPS(VideoDevice &, …)`
fn update_fps(dev: &VideoDevice, format: i64, interval: i64, cx: i32, cy: i32, props: &mut Properties) {
    clear(props, FRAME_INTERVAL);
    add_int(props, FRAME_INTERVAL, TEXT_FPS_MATCHING, FPS_MATCHING, false);
    add_int(props, FRAME_INTERVAL, TEXT_FPS_HIGHEST, FPS_HIGHEST, false);
    let mut added = interval == FPS_HIGHEST || interval == FPS_MATCHING;
    for (text, fi) in FPS_FORMATS {
        let mut did_match = false;
        let available = caps_match(dev, |c| {
            resolution_ok(c, cx, cy)
                && {
                    let m = format_matches(format, c.format);
                    did_match |= m;
                    m
                }
                && frame_rate_ok(c, fi)
        });
        if !available && interval != fi {
            continue;
        }
        if interval == fi {
            added = true;
        }
        add_int(props, FRAME_INTERVAL, text, fi, !available);
    }
    if !added {
        add_int(props, FRAME_INTERVAL, &fps_name(interval), interval, true);
    }
}

/// `UpdateVideoFormats(VideoDevice &, …)`
fn update_video_formats(dev: &VideoDevice, format: i64, cx: i32, cy: i32, interval: i64, props: &mut Properties) {
    let mut formats = BTreeSet::from([vf::ANY]);
    caps_match(dev, |c| {
        resolution_ok(c, cx, cy) && frame_rate_ok(c, interval) && {
            formats.insert(c.format);
            false
        }
    });
    clear(props, VIDEO_FORMAT);
    let mut added = false;
    for (f, name) in FORMAT_NAMES {
        let available = formats.contains(&f);
        if !available && f != format {
            continue;
        }
        if f == format {
            added = true;
        }
        add_int(props, VIDEO_FORMAT, name, f, !available);
    }
    if !added {
        add_int(props, VIDEO_FORMAT, &format_name(format), format, true);
    }
}

/// `UpdateFPS(long long, obs_property_t *)` : périphérique absent.
fn update_fps_alone(interval: i64, props: &mut Properties) -> bool {
    let size = list_count(props, FRAME_INTERVAL);
    let mut name = String::new();
    for i in 0..size {
        if list_item_int(props, FRAME_INTERVAL, i) != Some(interval) {
            continue;
        }
        if let Some(p) = props.get_mut(FRAME_INTERVAL) {
            p.list_item_disable(i, true);
        }
        if size == 1 {
            return false;
        }
        name = list_item_name(props, FRAME_INTERVAL, i);
        break;
    }
    clear(props, FRAME_INTERVAL);
    if name.is_empty() {
        name = fps_name(interval);
    }
    add_int(props, FRAME_INTERVAL, &name, interval, true);
    true
}

/// `UpdateVideoFormats(VideoFormat, obs_property_t *)` : périphérique absent.
fn update_video_formats_alone(format: i64, props: &mut Properties) -> bool {
    let size = list_count(props, VIDEO_FORMAT);
    let mut name = String::new();
    for i in 0..size {
        if list_item_int(props, VIDEO_FORMAT, i) != Some(format) {
            continue;
        }
        if size == 1 {
            return false;
        }
        name = list_item_name(props, VIDEO_FORMAT, i);
        break;
    }
    clear(props, VIDEO_FORMAT);
    if name.is_empty() {
        name = format_name(format);
    }
    add_int(props, VIDEO_FORMAT, &name, format, true);
    true
}

// ------------------------------------------------------------ rappels

/// `UpdateDeviceList`
fn update_device_list(props: &mut Properties, id: &str) -> bool {
    let Some(p) = props.get_mut(VIDEO_DEVICE_ID) else { return false };
    let items = p.list().map(|d| d.items.clone()).unwrap_or_default();
    let found = items.iter().any(|it| matches!(&it.value, ListValue::String(Some(v)) if v == id));
    let disabled_unknown =
        items.iter().any(|it| it.disabled && !matches!(&it.value, ListValue::String(Some(v)) if v == id));
    if !found && !disabled_unknown {
        // `AddDevice(list, id)` : rien si l'identifiant ne se décode pas.
        if let Some((name, _)) = decode_id(id)
            && let Some(i) = p.list_add_string(&name, id)
        {
            p.list_item_disable(i, true);
        }
        return true;
    }
    if found && !disabled_unknown {
        return false;
    }
    let mut i = 0;
    while i < p.list_item_count() {
        if p.list().is_some_and(|d| d.items[i].disabled) {
            p.list_item_remove(i);
        } else {
            i += 1;
        }
    }
    true
}

/// `DeviceSelectionChanged`
fn device_selection_changed(props: &mut Properties, s: &mut Data, devs: &Devices) -> bool {
    let id = s.get_string(VIDEO_DEVICE_ID).to_owned();
    let old_id = s.get_string(LAST_VIDEO_DEV_ID).to_owned();
    let updated = update_device_list(props, &id);
    let Some(dev) = devs.get(&id) else { return !updated };
    let mut res = Vec::new();
    for c in &dev.caps {
        insert_resolution(&mut res, c.min_cx, c.min_cy);
        insert_resolution(&mut res, c.max_cx, c.max_cy);
    }
    if let Some(p) = props.get_mut(RESOLUTION) {
        p.list_clear();
        for (cx, cy) in res.iter().rev() {
            let r = format!("{cx}x{cy}");
            p.list_add_string(&r, &r);
        }
    }
    // Seulement si le périphérique a vraiment changé.
    if id.is_empty() || old_id.is_empty() || id != old_id {
        res_type_changed(props, s, devs);
        s.set_string(LAST_VIDEO_DEV_ID, &id);
    }
    true
}

/// `ResTypeChanged`
fn res_type_changed(props: &mut Properties, s: &mut Data, devs: &Devices) -> bool {
    let val = s.get_int(RES_TYPE);
    let enabled = val != RES_PREFERRED;
    for key in [RESOLUTION, FRAME_INTERVAL, VIDEO_FORMAT] {
        if let Some(p) = props.get_mut(key) {
            p.set_enabled(enabled);
        }
    }
    if val == RES_CUSTOM {
        device_resolution_changed(props, s, devs);
    } else {
        s.unset_autoselect_value(FRAME_INTERVAL);
    }
    true
}

/// `SetResolution`
fn set_resolution(props: &mut Properties, s: &mut Data, res: &str, autoselect: bool, devs: &Devices) -> bool {
    if autoselect {
        s.set_autoselect_string(RESOLUTION, res);
    } else {
        s.unset_autoselect_value(RESOLUTION);
    }
    device_interval_changed(props, s, devs);
    if !autoselect {
        s.set_string(LAST_RESOLUTION, res);
    }
    true
}

/// `DeviceResolutionChanged`
fn device_resolution_changed(props: &mut Properties, s: &mut Data, devs: &Devices) -> bool {
    let res = s.get_string(RESOLUTION).to_owned();
    let last = s.get_string(LAST_RESOLUTION).to_owned();
    let Some(dev) = devs.get(s.get_string(VIDEO_DEVICE_ID)) else { return false };
    let try_res = |r: &str| convert_res(r).is_some_and(|(cx, cy)| device_resolution_ok(dev, cx, cy));
    if try_res(&res) {
        return set_resolution(props, s, &res, false, devs);
    }
    if try_res(&last) {
        return set_resolution(props, s, &last, true, devs);
    }
    false
}

/// `DeviceIntervalChanged`
fn device_interval_changed(props: &mut Properties, s: &mut Data, devs: &Devices) -> bool {
    let mut val = s.get_int(FRAME_INTERVAL);
    let Some(dev) = devs.get(s.get_string(VIDEO_DEVICE_ID)) else { return update_fps_alone(val, props) };
    let Ok((cx, cy)) = determine_resolution(s, dev) else {
        update_video_formats(dev, vf::ANY, 0, 0, 0, props);
        update_fps(dev, vf::ANY, 0, 0, 0, props);
        return true;
    };
    if s.get_int(RES_TYPE) != RES_CUSTOM {
        return true;
    }
    if val == FPS_MATCHING {
        val = obs_interval();
    }
    let format = s.get_int(VIDEO_FORMAT);
    let mut format_matched = false;
    let mut best = i64::MAX;
    let supported = caps_match(dev, |c| {
        resolution_ok(c, cx, cy)
            && {
                let m = format_matches(format, c.format);
                format_matched |= m;
                m
            }
            && {
                // `ClosestFrameRateSelector`
                let current = frame_rate_interval(c, val);
                if (i128::from(val) - i128::from(best)).abs() > (i128::from(val) - i128::from(current)).abs() {
                    best = current;
                }
                true
            }
            && frame_rate_ok(c, val)
    });
    if format_matched && !supported && best != val {
        let listed = FPS_FORMATS
            .iter()
            .find(|f| (i128::from(f.1) - i128::from(best)).abs() < i128::from(DEVICE_INTERVAL_DIFF_LIMIT))
            .map_or(0, |f| f.1);
        if listed != val {
            s.set_autoselect_int(FRAME_INTERVAL, listed);
            val = listed;
        }
    } else {
        s.unset_autoselect_value(FRAME_INTERVAL);
    }
    update_video_formats(dev, format, cx, cy, val, props);
    update_fps(dev, format, val, cx, cy, props);
    true
}

/// `VideoFormatChanged`
fn video_format_changed(props: &mut Properties, s: &mut Data, devs: &Devices) -> bool {
    let cur = s.get_int(VIDEO_FORMAT);
    let Some(dev) = devs.get(s.get_string(VIDEO_DEVICE_ID)) else { return update_video_formats_alone(cur, props) };
    match determine_resolution(s, dev) {
        Err((cx, cy)) => {
            update_video_formats(dev, vf::ANY, cx, cy, 0, props);
            update_fps(dev, vf::ANY, 0, 0, 0, props);
        }
        Ok((cx, cy)) => {
            let interval = s.get_int(FRAME_INTERVAL);
            update_video_formats(dev, cur, cx, cy, interval, props);
            update_fps(dev, cur, interval, cx, cy, props);
        }
    }
    true
}

// ------------------------------------------------------------ schéma

/// `GetDShowDefaults`
pub fn defaults(s: &mut Data) {
    s.set_default_int(FRAME_INTERVAL, FPS_MATCHING);
    s.set_default_int(RES_TYPE, RES_PREFERRED);
    s.set_default_int(VIDEO_FORMAT, vf::ANY);
    s.set_default_bool("active", true);
    s.set_default_string("color_space", "default");
    s.set_default_string("color_range", "default");
    s.set_default_int(AUDIO_OUTPUT_MODE, 0);
    s.set_default_bool("autorotation", true);
    s.set_default_bool("hw_decode", false);
}

const BUFFERING_TT: &str = "Activer la mise en mémoire tampon permet de conserver un flux vidéo/audio fluide et sans \
accrocs, au prix\nd'un peu de latence. Si vous utilisez la mise en mémoire tampon avec une carte de capture vidéo, il \
est\nrecommandé de configurer la carte et OBS sur le même débit d'images pour un résultat optimal.\n\nDésactiver la \
mise en mémoire tampon permet de réduire la latence, au prix d'éventuelles pertes d'images\n\nL'auto-détection active \
la mise en mémoire tampon si le périphérique a de la latence, et la désactive le cas échéant.";

/// `GetDShowProperties`, avec les périphériques donnés ; `active` :
/// `DShowInput::active` (texte du premier bouton).
pub fn properties(devs: Arc<Devices>, active: bool) -> Properties {
    let mut p = Properties::new();
    if let Some(l) = p.add_list(VIDEO_DEVICE_ID, "Périphérique", ComboType::List, ComboFormat::String) {
        for d in &devs.video {
            l.list_add_string(&d.name, &device_id(&d.name, &d.path));
        }
        let d = devs.clone();
        l.set_modified_callback(move |props, _, s| device_selection_changed(props, s, &d));
    }
    // L'effet de chaque bouton passe par l'application, qui tient la
    // source (`ActivateClicked`, `VideoConfigClicked`, `CrossbarConfigClicked`).
    p.add_button("activate", if active { "Désactiver" } else { "Activer" }, |_, _| true);
    p.add_button("video_config", "Configurer la vidéo", |_, _| false);
    p.add_button("xbar_config", "Réglages des entrées", |_, _| false);
    p.add_bool("deactivate_when_not_showing", "Désactiver si non-affiché");
    if let Some(l) = p.add_list(RES_TYPE, "Type de résolution/FPS", ComboType::List, ComboFormat::Int) {
        let d = devs.clone();
        l.set_modified_callback(move |props, _, s| res_type_changed(props, s, &d));
        l.list_add_int("Paramètres par défaut du périphérique", RES_PREFERRED);
        l.list_add_int("Personnalisé", RES_CUSTOM);
    }
    if let Some(l) = p.add_list(RESOLUTION, "Résolution", ComboType::Editable, ComboFormat::String) {
        let d = devs.clone();
        l.set_modified_callback(move |props, _, s| device_resolution_changed(props, s, &d));
    }
    if let Some(l) = p.add_list(FRAME_INTERVAL, "FPS", ComboType::List, ComboFormat::Int) {
        let d = devs.clone();
        l.set_modified_callback(move |props, _, s| device_interval_changed(props, s, &d));
    }
    if let Some(l) = p.add_list(VIDEO_FORMAT, "Format vidéo", ComboType::List, ComboFormat::Int) {
        let d = devs.clone();
        l.set_modified_callback(move |props, _, s| video_format_changed(props, s, &d));
    }
    if let Some(l) = p.add_list("color_space", "Espace de couleurs YUV", ComboType::List, ComboFormat::String) {
        l.list_add_string("Par défaut", "default");
        l.list_add_string("Rec. 709", "709");
        l.list_add_string("Rec. 601", "601");
        l.list_add_string("Rec. 2100 (PQ)", "2100PQ");
        l.list_add_string("Rec. 2100 (HLG)", "2100HLG");
    }
    if let Some(l) = p.add_list("color_range", "Gamme de couleurs YUV", ComboType::List, ComboFormat::String) {
        l.list_add_string("Par défaut", "default");
        l.list_add_string("Limité", "partial");
        l.list_add_string("Complète", "full");
    }
    if let Some(l) = p.add_list("buffering", "Mise en mémoire tampon", ComboType::List, ComboFormat::Int) {
        l.list_add_int("Détection automatique", 0);
        l.list_add_int("Activer", 1);
        l.list_add_int("Désactiver", 2);
        l.set_long_description(Some(BUFFERING_TT));
    }
    p.add_bool("flip_vertically", "Retourner verticalement");
    p.add_bool("autorotation", "Appliquer les données de rotation de l'appareil photo (si disponible)");
    p.add_bool("hw_decode", "Utiliser le décodage matériel lorsqu'il est disponible");
    if let Some(l) = p.add_list(AUDIO_OUTPUT_MODE, "Mode de sortie audio", ComboType::List, ComboFormat::Int) {
        l.list_add_int("Capturer uniquement l'audio", 0);
        l.list_add_int("Sortie audio du Bureau (DirectSound)", 1);
        l.list_add_int("Sortie audio du Bureau (WaveOut)", 2);
    }
    if devs.audio.is_empty() {
        return p;
    }
    if let Some(b) = p.add_bool(USE_CUSTOM_AUDIO, "Utiliser un périphérique audio personnalisé") {
        b.set_modified_callback(|props, _, s| {
            if let Some(p) = props.get_mut(AUDIO_DEVICE_ID) {
                p.set_visible(s.get_bool(USE_CUSTOM_AUDIO));
            }
            true
        });
    }
    if let Some(l) = p.add_list(AUDIO_DEVICE_ID, "Périphérique audio", ComboType::List, ComboFormat::String) {
        for a in &devs.audio {
            l.list_add_string(&a.name, &device_id(&a.name, &a.path));
        }
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cap(cx: i32, cy: i32, fmt: i64, min_i: i64, max_i: i64) -> VideoCap {
        VideoCap {
            min_cx: cx,
            max_cx: cx,
            min_cy: cy,
            max_cy: cy,
            granularity_cx: 1,
            granularity_cy: 1,
            min_interval: min_i,
            max_interval: max_i,
            format: fmt,
        }
    }

    /// Une carte comme l'Elgato 4K Pro de ce PC : 1080p en YUY2/NV12
    /// (30 à 60 i/s), 2160p en YUY2.
    fn devs() -> Arc<Devices> {
        Arc::new(Devices {
            video: vec![VideoDevice {
                name: "Carte: test".into(),
                path: "\\\\?\\usb#1".into(),
                caps: vec![
                    cap(1920, 1080, vf::YUY2, 166_666, 333_667),
                    cap(1920, 1080, vf::NV12, 166_666, 333_667),
                    cap(3840, 2160, vf::YUY2, 166_666, 333_667),
                    cap(1280, 720, vf::MJPEG, 333_333, 333_333),
                ],
                audio_attached: true,
                separate_audio_filter: true,
            }],
            audio: vec![AudioDevice { name: "Micro".into(), path: String::new() }],
        })
    }

    /// `UpdateAudioConfig` : son du périphérique, périphérique choisi,
    /// identifiant illisible, aucun son.
    #[test]
    fn demande_de_son() {
        let d = devs();
        let dev = &d.video[0];
        let mut s = Data::new();
        defaults(&mut s);
        let setup = |custom, mode| AudioRequest::Setup { custom, separate: true, mode, sample_rate: 44100 };
        assert_eq!(audio_request(&s, dev, 44100), setup(None, AudioMode::Capture));
        s.set_int(AUDIO_OUTPUT_MODE, 2);
        assert_eq!(audio_request(&s, dev, 44100), setup(None, AudioMode::WaveOut));
        s.set_bool(USE_CUSTOM_AUDIO, true);
        s.set_string(AUDIO_DEVICE_ID, &device_id("Micro", ""));
        assert_eq!(audio_request(&s, dev, 44100), setup(Some(("Micro".into(), String::new())), AudioMode::WaveOut));
        s.set_string(AUDIO_DEVICE_ID, "");
        assert_eq!(audio_request(&s, dev, 44100), AudioRequest::BadDeviceId);
        let mute = VideoDevice { audio_attached: false, separate_audio_filter: false, ..dev.clone() };
        s.set_bool(USE_CUSTOM_AUDIO, false);
        assert_eq!(audio_request(&s, &mute, 44100), AudioRequest::NoAudio);
        // L'activation porte la demande avec la configuration vidéo.
        s.set_string(VIDEO_DEVICE_ID, &device_id(&dev.name, &dev.path));
        let a = activation(&s, &d.video, 48000).expect("activation");
        assert!(a.video.use_default_config);
        assert_eq!(
            a.audio,
            AudioRequest::Setup { custom: None, separate: true, mode: AudioMode::WaveOut, sample_rate: 48000 }
        );
        assert_eq!(a.buffering, Buffering::Auto);
        s.set_int("buffering", 2);
        assert_eq!(activation(&s, &d.video, 48000).map(|a| a.buffering), Some(Buffering::Off));
    }

    fn items(p: &Properties, key: &str) -> Vec<(String, bool)> {
        p.get(key)
            .and_then(|p| p.list())
            .map(|d| d.items.iter().map(|it| (it.name.clone().unwrap_or_default().to_string(), it.disabled)).collect())
            .unwrap_or_default()
    }

    fn build(s: &mut Data) -> Properties {
        defaults(s);
        let mut p = properties(devs(), true);
        p.apply_settings(s);
        p
    }

    #[test]
    fn identifiant_et_resolutions() {
        let id = device_id("Carte: test", "\\\\?\\usb#1");
        assert_eq!(id, "Carte#3A test:\\\\?\\usb#221");
        assert_eq!(decode_id(&id), Some(("Carte: test".into(), "\\\\?\\usb#1".into())));
        assert_eq!(decode_id(""), None);
        assert_eq!(convert_res(" 1920x1080"), Some((1920, 1080)));
        assert_eq!(convert_res("1920 x1080"), None);
        assert_eq!(scan_res("1280x"), (Some(1280), None));
        assert_eq!(convert_res("640x480 trailing"), Some((640, 480)));
        assert_eq!(fps_name(333_333), "30");
        assert_eq!(fps_name(400_000), "25");
        assert_eq!(fps_name(123_457), "80.999862");
        assert_eq!(format_name(12), "Inconnu (12)");
        assert_eq!(FPS_FORMATS[12].1, 333_666);
    }

    #[test]
    fn preferes_puis_personnalise() {
        let mut s = Data::new();
        s.set_string(VIDEO_DEVICE_ID, &device_id("Carte: test", "\\\\?\\usb#1"));
        let p = build(&mut s);
        // Résolutions du plus grand au plus petit, sans doublon.
        assert_eq!(
            items(&p, RESOLUTION).into_iter().map(|i| i.0).collect::<Vec<_>>(),
            ["3840x2160", "1920x1080", "1280x720"]
        );
        // Réglages du périphérique : lignes vidéo grisées.
        assert!(!p.get(RESOLUTION).unwrap().enabled());
        assert_eq!(s.get_string(LAST_VIDEO_DEV_ID), s.get_string(VIDEO_DEVICE_ID));

        s.set_int(RES_TYPE, RES_CUSTOM);
        s.set_string(RESOLUTION, "1920x1080");
        let p = build(&mut s);
        assert!(p.get(RESOLUTION).unwrap().enabled());
        assert_eq!(s.get_string(LAST_RESOLUTION), "1920x1080");
        let fps = items(&p, FRAME_INTERVAL);
        assert_eq!(fps[0].0, TEXT_FPS_MATCHING);
        assert!(fps.iter().any(|f| f.0 == "60" && !f.1));
        assert!(fps.iter().any(|f| f.0 == "30" && !f.1));
        assert!(!fps.iter().any(|f| f.0 == "120"));
        let formats: Vec<String> = items(&p, VIDEO_FORMAT).into_iter().map(|i| i.0).collect();
        assert_eq!(formats, ["Tous", "NV12", "YUY2"]);
    }

    #[test]
    fn frequence_proche_choisie_automatiquement() {
        let mut s = Data::new();
        s.set_string(VIDEO_DEVICE_ID, &device_id("Carte: test", "\\\\?\\usb#1"));
        s.set_int(RES_TYPE, RES_CUSTOM);
        s.set_string(RESOLUTION, "1280x720");
        s.set_int(FRAME_INTERVAL, 10_000_000 / 60);
        let p = build(&mut s);
        // La 720p ne fait que 30 i/s : 30 est retenu en autoselect.
        assert_eq!(s.get_autoselect_int(FRAME_INTERVAL), 333_333);
        let fps = items(&p, FRAME_INTERVAL);
        assert!(fps.iter().any(|f| f.0 == "30" && !f.1));
        // Résolution inconnue : la dernière connue sert, en autoselect.
        s.set_string(RESOLUTION, "100x100");
        build(&mut s);
        assert_eq!(s.get_autoselect_string(RESOLUTION), "1280x720");
    }

    #[test]
    fn peripherique_absent_et_audio() {
        let mut s = Data::new();
        s.set_string(VIDEO_DEVICE_ID, &device_id("Débranchée", "x"));
        s.set_int(FRAME_INTERVAL, 400_000);
        s.set_int(VIDEO_FORMAT, vf::MJPEG);
        let p = build(&mut s);
        let devs = items(&p, VIDEO_DEVICE_ID);
        assert_eq!(devs.last().unwrap(), &("Débranchée".to_owned(), true));
        assert_eq!(items(&p, FRAME_INTERVAL), [("25".to_owned(), true)]);
        assert_eq!(items(&p, VIDEO_FORMAT), [("MJPEG".to_owned(), true)]);
        assert!(!p.get(AUDIO_DEVICE_ID).unwrap().visible());
        s.set_bool(USE_CUSTOM_AUDIO, true);
        let p = build(&mut s);
        assert!(p.get(AUDIO_DEVICE_ID).unwrap().visible());
    }
}
