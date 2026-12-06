//! Capture de jeu (`game-capture.c` de `win-capture`) : le crochet
//! graphique d'OBS (`graphics-hook64.dll` / `graphics-hook32.dll`, livré avec
//! OBS) est injecté dans le processus du jeu, puis la capture suit le même
//! protocole qu'OBS : mémoire partagée `CaptureHook_HookInfo<pid>`
//! (`struct hook_info`), événements `CaptureHook_*`, tube de journal
//! `CaptureHook_Pipe<pid>`, puis texture partagée D3D11 ou copie en mémoire
//! partagée (mode « compatibilité SLI/Crossfire »).
//!
//! Les adresses des fonctions à détourner viennent de
//! `get-graphics-offsets64.exe` / `32.exe` d'OBS, lancés une fois comme
//! `load_graphics_offsets`.
//!
//! Le moteur vidéo de ce programme n'est pas celui d'OBS : la texture
//! partagée est ouverte par un périphérique D3D11 à part, copiée en mémoire
//! et envoyée au moteur comme les autres captures.

use crate::capture::WindowInfo;
use crate::screen::{ColorSpace, CursorCapture, Frame, Pixels};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

/// `HOOK_VER_MAJOR` de `graphics-hook-ver.h`.
pub const HOOK_VER_MAJOR: u32 = 1;
pub const HOOK_VER_MINOR: u32 = 8;

const DEFAULT_RETRY_INTERVAL: f32 = 2.0;
const ERROR_RETRY_INTERVAL: f32 = 4.0;

/// `enum capture_mode`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Any,
    Window,
    Hotkey,
}

impl Mode {
    /// `capture_mode` des réglages (`any_fullscreen` pour toute autre
    /// valeur).
    pub fn from_setting(s: &str) -> Self {
        match s {
            "window" => Self::Window,
            "hotkey" => Self::Hotkey,
            _ => Self::Any,
        }
    }
}

/// `struct game_capture_config`
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Config {
    pub mode: Mode,
    /// `ms_build_window_strings` de `window` (`None` : chaîne vide ou
    /// illisible).
    pub window: Option<WindowInfo>,
    /// `window` non vide (`activate_hook`).
    pub window_set: bool,
    pub priority: i64,
    pub force_shmem: bool,
    pub cursor: bool,
    pub allow_transparency: bool,
    pub premultiplied_alpha: bool,
    pub limit_framerate: bool,
    pub capture_overlays: bool,
    pub anticheat_hook: bool,
    pub hook_rate: i64,
    pub is_10a2_2100pq: bool,
}

impl Config {
    /// `capture_needs_reset`
    pub fn needs_reset(&self, old: &Config) -> bool {
        if self.mode != old.mode {
            return true;
        }
        if self.mode == Mode::Window
            && (self.window.as_ref().map(|w| (&w.class, &w.title, &w.exe))
                != old.window.as_ref().map(|w| (&w.class, &w.title, &w.exe))
                || self.priority != old.priority)
        {
            return true;
        }
        self.force_shmem != old.force_shmem
            || self.limit_framerate != old.limit_framerate
            || self.capture_overlays != old.capture_overlays
    }
}

/// `GetForegroundWindow` (raccourci « Capturer la fenêtre au premier
/// plan »).
pub fn foreground_window() -> isize {
    #[cfg(windows)]
    // SAFETY : sans argument.
    return unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() } as isize;
    #[cfg(not(windows))]
    0
}

/// `hook_rate_to_float`
pub fn hook_rate_to_float(rate: i64) -> f32 {
    match rate {
        0 => 2.0,
        2 => 0.5,
        3 => 0.1,
        _ => 1.0,
    }
}

/// `blacklisted_exes`
const BLACKLISTED: [&str; 20] = [
    "explorer",
    "steam",
    "battle.net",
    "galaxyclient",
    "skype",
    "uplay",
    "origin",
    "devenv",
    "taskmgr",
    "chrome",
    "discord",
    "firefox",
    "systemsettings",
    "applicationframehost",
    "cmd",
    "shellexperiencehost",
    "winstore.app",
    "searchui",
    "lockapp",
    "windowsinternal.composableshell.experiences.textinput.inputapp",
];

/// `is_blacklisted_exe`
pub fn is_blacklisted_exe(exe: &str) -> bool {
    BLACKLISTED.iter().any(|b| format!("{b}.exe").eq_ignore_ascii_case(exe))
}

/// `struct graphics_offsets` (adresses relatives dans les DLL du système).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct GraphicsOffsets {
    pub d3d8_present: u32,
    pub d3d9_present: u32,
    pub d3d9_present_ex: u32,
    pub d3d9_present_swap: u32,
    pub d3d9_clsoff: u32,
    pub d3d9_is_d3d9ex_clsoff: u32,
    pub dxgi_present: u32,
    pub dxgi_resize: u32,
    pub dxgi_present1: u32,
    pub ddraw: [u32; 8],
    pub dxgi2_release: u32,
    pub d3d12_execute_command_lists: u32,
}

/// `str_to_uint64` de `config-file.c` : `0x` en hexadécimal, sinon en
/// décimal (`strtoull` : chiffres en tête seulement).
fn str_to_u64(s: &str) -> u64 {
    let (digits, radix) = match s.strip_prefix("0x") {
        Some(h) => (h, 16),
        None => (s, 10),
    };
    let end = digits.find(|c: char| !c.is_digit(radix)).unwrap_or(digits.len());
    u64::from_str_radix(&digits[..end], radix).unwrap_or(0)
}

/// `load_offsets_from_string` : sortie de `get-graphics-offsets`.
pub fn parse_offsets(text: &str) -> Option<GraphicsOffsets> {
    let mut section = String::new();
    let mut o = GraphicsOffsets::default();
    let mut any = false;
    for line in text.lines() {
        let line = line.trim();
        if let Some(s) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = s.to_owned();
            any = true;
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let v = str_to_u64(v.trim()) as u32;
        match (section.as_str(), k.trim()) {
            ("d3d8", "present") => o.d3d8_present = v,
            ("d3d9", "present") => o.d3d9_present = v,
            ("d3d9", "present_ex") => o.d3d9_present_ex = v,
            ("d3d9", "present_swap") => o.d3d9_present_swap = v,
            ("d3d9", "d3d9_clsoff") => o.d3d9_clsoff = v,
            ("d3d9", "is_d3d9ex_clsoff") => o.d3d9_is_d3d9ex_clsoff = v,
            ("dxgi", "present") => o.dxgi_present = v,
            ("dxgi", "present1") => o.dxgi_present1 = v,
            ("dxgi", "resize") => o.dxgi_resize = v,
            ("dxgi", "release") => o.dxgi2_release = v,
            _ => {}
        }
    }
    any.then_some(o)
}

/// Dossier `data/obs-plugins/win-capture` d'OBS et ses fichiers.
#[derive(Clone, Debug)]
pub struct Files {
    pub dir: PathBuf,
}

impl Files {
    pub fn new(dir: &Path) -> Self {
        Self { dir: dir.to_owned() }
    }

    /// `get_hook_path` : la copie de `%ProgramData%\obs-studio-hook` si
    /// OBS l'a faite (`update_hook_file`), sinon celle du dossier d'OBS.
    pub fn hook_path(&self, b64: bool) -> PathBuf {
        let name = if b64 { "graphics-hook64.dll" } else { "graphics-hook32.dll" };
        if let Some(pd) = std::env::var_os("ProgramData") {
            let p = PathBuf::from(pd).join("obs-studio-hook").join(name);
            if p.is_file() {
                return p;
            }
        }
        self.dir.join(name)
    }

    pub fn inject_helper(&self, b64: bool) -> PathBuf {
        self.dir.join(if b64 { "inject-helper64.exe" } else { "inject-helper32.exe" })
    }

    pub fn offsets_exe(&self, b64: bool) -> PathBuf {
        self.dir.join(if b64 { "get-graphics-offsets64.exe" } else { "get-graphics-offsets32.exe" })
    }
}

/// `offsets32`, `offsets64` : lus une fois (`init_hooks`).
static OFFSETS: OnceLock<(GraphicsOffsets, GraphicsOffsets)> = OnceLock::new();

/// `load_graphics_offsets` des deux architectures (64 bits d'abord, puis
/// 32 bits s'il a réussi, comme `init_hooks`).
pub fn offsets(files: &Files) -> (GraphicsOffsets, GraphicsOffsets) {
    *OFFSETS.get_or_init(|| {
        let run = |b64: bool| -> Option<GraphicsOffsets> {
            let exe = files.offsets_exe(b64);
            let name = exe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let mut cmd = std::process::Command::new(&exe);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            let out = match cmd.output() {
                Ok(o) => o,
                Err(_) => {
                    log::info!("load_graphics_offsets: Failed to start '{name}'");
                    return None;
                }
            };
            let text = String::from_utf8_lossy(&out.stdout);
            if text.is_empty() {
                log::info!("load_graphics_offsets: Failed to read from '{name}'");
                return None;
            }
            let o = parse_offsets(&text);
            if o.is_none() {
                log::info!("load_graphics_offsets: Failed to load string");
            }
            o
        };
        let o64 = run(true);
        let o32 = if o64.is_some() { run(false) } else { None };
        (o32.unwrap_or_default(), o64.unwrap_or_default())
    })
}

// ---------------------------------------------------------------------------
// Conversions des pixels

/// Formats DXGI que le crochet peut donner.
pub mod dxgi {
    pub const R32G32B32A32_FLOAT: u32 = 2;
    pub const R16G16B16A16_TYPELESS: u32 = 9;
    pub const R16G16B16A16_FLOAT: u32 = 10;
    pub const R16G16B16A16_UNORM: u32 = 11;
    pub const R10G10B10A2_TYPELESS: u32 = 23;
    pub const R10G10B10A2_UNORM: u32 = 24;
    pub const R8G8B8A8_TYPELESS: u32 = 27;
    pub const R8G8B8A8_UNORM: u32 = 28;
    pub const R8G8B8A8_UNORM_SRGB: u32 = 29;
    pub const B5G6R5_UNORM: u32 = 85;
    pub const B5G5R5A1_UNORM: u32 = 86;
    pub const B8G8R8A8_UNORM: u32 = 87;
    pub const B8G8R8X8_UNORM: u32 = 88;
    pub const B8G8R8A8_TYPELESS: u32 = 90;
    pub const B8G8R8A8_UNORM_SRGB: u32 = 91;
    pub const B8G8R8X8_TYPELESS: u32 = 92;
    pub const B8G8R8X8_UNORM_SRGB: u32 = 93;
}

/// Format de la texture vu par le moteur (`convert_format`,
/// `convert_dxgi_texture_format`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Rgba,
    Bgrx,
    Bgra,
    R10G10B10A2,
    Rgba16,
    Rgba16F,
    Rgba32F,
    B5G6R5,
    B5G5R5A1,
}

impl Format {
    pub fn from_dxgi(f: u32) -> Option<Self> {
        use dxgi::*;
        Some(match f {
            R8G8B8A8_UNORM | R8G8B8A8_TYPELESS | R8G8B8A8_UNORM_SRGB => Self::Rgba,
            B8G8R8X8_UNORM | B8G8R8X8_TYPELESS | B8G8R8X8_UNORM_SRGB => Self::Bgrx,
            B8G8R8A8_UNORM | B8G8R8A8_TYPELESS | B8G8R8A8_UNORM_SRGB => Self::Bgra,
            R10G10B10A2_UNORM | R10G10B10A2_TYPELESS => Self::R10G10B10A2,
            R16G16B16A16_UNORM => Self::Rgba16,
            R16G16B16A16_FLOAT | R16G16B16A16_TYPELESS => Self::Rgba16F,
            R32G32B32A32_FLOAT => Self::Rgba32F,
            B5G6R5_UNORM => Self::B5G6R5,
            B5G5R5A1_UNORM => Self::B5G5R5A1,
            _ => return None,
        })
    }

    /// Octets par pixel.
    pub fn bpp(self) -> usize {
        match self {
            Self::B5G6R5 | Self::B5G5R5A1 => 2,
            Self::Rgba16 | Self::Rgba16F => 8,
            Self::Rgba32F => 16,
            _ => 4,
        }
    }
}

/// `copy_b5g6r5_tex` : un pixel BGRA (u32 petit-boutiste).
pub fn b5g6r5_to_bgra(p: u16) -> u32 {
    let p = u32::from(p);
    let blue = ((p & 0x1F) << 3) + 3;
    let green = ((p & 0x7E0) + 8) << 5;
    let red = ((p & 0xF800) + 0x300) << 8;
    0xFF00_0000 | blue | green | red
}

/// `copy_b5g5r5a1_tex`
pub fn b5g5r5a1_to_bgra(p: u16) -> u32 {
    let p = u32::from(p);
    let blue = ((p & 0x1F) << 3) + 3;
    let green = ((p & 0x3E0) + 0xC) << 6;
    let red = ((p & 0x7C00) + 0x180) << 9;
    let alpha = !(((p & 0x8000) >> 15).wrapping_sub(1)) & 0xFF00_0000;
    red | alpha | blue | green
}

/// `f32` vers demi-flottant (arrondi au plus proche).
pub fn f32_to_f16(v: f32) -> u16 {
    let x = v.to_bits();
    let sign = ((x >> 16) & 0x8000) as u16;
    let exp = ((x >> 23) & 0xFF) as i32;
    let mant = x & 0x7F_FFFF;
    if exp == 0xFF {
        return sign | 0x7C00 | if mant != 0 { 0x200 } else { 0 };
    }
    let e = exp - 127 + 15;
    if e >= 0x1F {
        return sign | 0x7C00;
    }
    if e <= 0 {
        if e < -10 {
            return sign;
        }
        let m = mant | 0x80_0000;
        let shift = (14 - e) as u32;
        let half = 1u32 << (shift - 1);
        let r = (m + half - 1 + ((m >> shift) & 1)) >> shift;
        return sign | r as u16;
    }
    let r = mant + 0xFFF + ((mant >> 13) & 1);
    if r & 0x80_0000 != 0 {
        let e = e + 1;
        if e >= 0x1F {
            return sign | 0x7C00;
        }
        return sign | ((e as u16) << 10);
    }
    sign | ((e as u16) << 10) | (r >> 13) as u16
}

/// Courbe PQ (ST 2084) inverse : valeur codée vers nits.
fn pq_to_nits(v: f32) -> f32 {
    const M1: f32 = 2610.0 / 16384.0;
    const M2: f32 = 2523.0 / 4096.0 * 128.0;
    const C1: f32 = 3424.0 / 4096.0;
    const C2: f32 = 2413.0 / 4096.0 * 32.0;
    const C3: f32 = 2392.0 / 4096.0 * 32.0;
    let p = v.clamp(0.0, 1.0).powf(1.0 / M2);
    ((p - C1).max(0.0) / (C2 - C3 * p)).powf(1.0 / M1) * 10000.0
}

/// `rec2020_to_rec709` de `color.effect`.
fn rec2020_to_709(c: [f32; 3]) -> [f32; 3] {
    [
        1.660_491 * c[0] - 0.587_641_1 * c[1] - 0.072_849_9 * c[2],
        -0.124_550_5 * c[0] + 1.132_9 * c[1] - 0.008_349_4 * c[2],
        -0.018_150_8 * c[0] - 0.100_578_9 * c[1] + 1.118_729_7 * c[2],
    ]
}

/// Image du crochet (lignes de `pitch` octets) vers une image du moteur :
/// 8 bits RGBA, ou demi-flottants scRGB (1,0 = 80 nits) pour les formats
/// HDR. `flip` : image à l'envers (OpenGL, `GS_FLIP_V`).
pub fn convert(src: &[u8], pitch: usize, w: u32, h: u32, f: Format, flip: bool, pq: bool) -> Option<Frame> {
    let (wu, hu) = (w as usize, h as usize);
    if wu == 0 || hu == 0 || pitch < wu * f.bpp() || src.len() < pitch * (hu - 1) + wu * f.bpp() {
        return None;
    }
    let row_in = |y: usize| {
        let y = if flip { hu - 1 - y } else { y };
        &src[y * pitch..y * pitch + wu * f.bpp()]
    };
    let hdr = matches!(f, Format::Rgba16F | Format::Rgba32F) || (f == Format::R10G10B10A2 && pq);
    if hdr {
        let mut out = vec![0u8; wu * hu * 8];
        for y in 0..hu {
            let r = row_in(y);
            let o = &mut out[y * wu * 8..(y + 1) * wu * 8];
            match f {
                Format::Rgba16F => o.copy_from_slice(r),
                Format::Rgba32F => {
                    for (i, c) in r.as_chunks::<4>().0.iter().enumerate() {
                        let v = f32::from_le_bytes([c[0], c[1], c[2], c[3]]);
                        o[i * 2..i * 2 + 2].copy_from_slice(&f32_to_f16(v).to_le_bytes());
                    }
                }
                _ => {
                    // R10G10B10A2 en PQ (BT.2100) : nits, BT.709, scRGB.
                    for (i, c) in r.as_chunks::<4>().0.iter().enumerate() {
                        let p = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
                        let ch = |s: u32| (((p >> s) & 0x3FF) as f32) / 1023.0;
                        let lin = rec2020_to_709([pq_to_nits(ch(0)), pq_to_nits(ch(10)), pq_to_nits(ch(20))]);
                        let a = ((p >> 30) & 3) as f32 / 3.0;
                        for (k, v) in [lin[0] / 80.0, lin[1] / 80.0, lin[2] / 80.0, a].into_iter().enumerate() {
                            o[i * 8 + k * 2..i * 8 + k * 2 + 2].copy_from_slice(&f32_to_f16(v).to_le_bytes());
                        }
                    }
                }
            }
        }
        return Some(Frame { width: w, height: h, pixels: Pixels::Rgba16F(out) });
    }
    let mut out = vec![0u8; wu * hu * 4];
    for y in 0..hu {
        let r = row_in(y);
        let o = &mut out[y * wu * 4..(y + 1) * wu * 4];
        match f {
            Format::Rgba => o.copy_from_slice(r),
            Format::Bgra | Format::Bgrx => {
                for (d, s) in o.as_chunks_mut::<4>().0.iter_mut().zip(r.as_chunks::<4>().0.iter()) {
                    d.copy_from_slice(&[s[2], s[1], s[0], if f == Format::Bgrx { 0xFF } else { s[3] }]);
                }
            }
            Format::R10G10B10A2 => {
                for (d, s) in o.as_chunks_mut::<4>().0.iter_mut().zip(r.as_chunks::<4>().0.iter()) {
                    let p = u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
                    let ch = |s: u32| (((p >> s) & 0x3FF) * 255 + 511) / 1023;
                    d.copy_from_slice(&[ch(0) as u8, ch(10) as u8, ch(20) as u8, (((p >> 30) & 3) * 85) as u8]);
                }
            }
            Format::Rgba16 => {
                for (d, s) in o.iter_mut().zip(r.as_chunks::<2>().0.iter()) {
                    *d = ((u32::from(u16::from_le_bytes([s[0], s[1]])) * 255 + 32767) / 65535) as u8;
                }
            }
            Format::B5G6R5 | Format::B5G5R5A1 => {
                for (d, s) in o.as_chunks_mut::<4>().0.iter_mut().zip(r.as_chunks::<2>().0.iter()) {
                    let p = u16::from_le_bytes([s[0], s[1]]);
                    let bgra = if f == Format::B5G6R5 { b5g6r5_to_bgra(p) } else { b5g5r5a1_to_bgra(p) };
                    let b = bgra.to_le_bytes();
                    d.copy_from_slice(&[b[2], b[1], b[0], b[3]]);
                }
            }
            Format::Rgba16F | Format::Rgba32F => unreachable!(),
        }
    }
    Some(Frame { width: w, height: h, pixels: Pixels::Rgba8(out) })
}

// ---------------------------------------------------------------------------
// La capture

/// Fenêtre accrochée (signal `hooked`, `get_hooked`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hooked {
    pub title: String,
    pub class: String,
    pub executable: String,
    /// La fenêtre (son audio : `reconfigure_audio_source`).
    pub window: isize,
}

/// `struct game_capture`
pub struct GameCapture {
    name: String,
    files: Files,
    cfg: Config,
    initial_config: bool,
    activate_hook: bool,
    retry_time: f32,
    retry_interval: f32,
    fps_reset_time: f32,
    wait_for_target_startup: bool,
    showing: bool,
    active: bool,
    capturing: bool,
    error_acquiring: bool,
    retrying: i32,
    /// Fenêtre cherchée (`title`, `class`, `executable`, `priority`).
    target: Option<WindowInfo>,
    priority: i64,
    hotkey_window: Option<isize>,
    deactivate_hook: bool,
    activate_hook_now: bool,
    cx: u32,
    cy: u32,
    frame: Option<(u64, Arc<Frame>)>,
    serial: u64,
    space: ColorSpace,
    hooked: Option<Hooked>,
    pub cursor: CursorCapture,
    cursor_hidden: bool,
    cursor_check_time: f32,
    fps: (u32, u32),
    #[cfg(windows)]
    hook: imp::Hook,
}

impl GameCapture {
    /// `game_capture_create`
    pub fn new(name: &str, files: Files) -> Self {
        Self {
            name: name.to_owned(),
            files,
            cfg: Config::default(),
            initial_config: true,
            activate_hook: false,
            retry_time: 0.0,
            retry_interval: DEFAULT_RETRY_INTERVAL,
            fps_reset_time: 0.0,
            wait_for_target_startup: false,
            showing: false,
            active: false,
            capturing: false,
            error_acquiring: false,
            retrying: 0,
            target: None,
            priority: 0,
            hotkey_window: None,
            deactivate_hook: false,
            activate_hook_now: false,
            cx: 0,
            cy: 0,
            frame: None,
            serial: 0,
            space: ColorSpace::Srgb,
            hooked: None,
            cursor: CursorCapture::default(),
            cursor_hidden: false,
            cursor_check_time: 0.0,
            fps: (30, 1),
            #[cfg(windows)]
            hook: imp::Hook::default(),
        }
    }

    fn info(&self, msg: &str) {
        log::info!("[game-capture: '{}'] {msg}", self.name);
    }

    fn warn(&self, msg: &str) {
        log::warn!("[game-capture: '{}'] {msg}", self.name);
    }

    /// Nom de la source dans le journal (`rename`).
    pub fn set_name(&mut self, name: &str) {
        name.clone_into(&mut self.name);
    }

    pub fn config(&self) -> &Config {
        &self.cfg
    }

    /// `game_capture_update`
    pub fn update(&mut self, cfg: Config) {
        let reset = cfg.needs_reset(&self.cfg);
        self.error_acquiring = false;
        self.activate_hook =
            if cfg.mode == Mode::Hotkey && self.cfg.mode != Mode::Hotkey { false } else { cfg.window_set };
        self.cfg = cfg;
        self.retry_interval = DEFAULT_RETRY_INTERVAL * hook_rate_to_float(self.cfg.hook_rate);
        self.wait_for_target_startup = false;
        self.target = None;
        if self.cfg.mode == Mode::Window {
            self.target = self.cfg.window.clone();
            self.priority = self.cfg.priority;
        }
        if !self.initial_config {
            if reset {
                self.stop_capture();
            }
        } else {
            self.initial_config = false;
        }
    }

    /// `hotkey_start` : la fenêtre au premier plan.
    pub fn hotkey_start(&mut self, foreground: isize) {
        if self.cfg.mode == Mode::Hotkey {
            self.info("Activate hotkey pressed");
            self.hotkey_window = Some(foreground);
            self.deactivate_hook = true;
            self.activate_hook_now = true;
        }
    }

    /// `hotkey_stop`
    pub fn hotkey_stop(&mut self) {
        if self.cfg.mode == Mode::Hotkey {
            self.info("Deactivate hotkey pressed");
            self.deactivate_hook = true;
        }
    }

    /// `game_capture_width` / `_height`
    pub fn size(&self) -> (u32, u32) {
        if self.active && self.capturing { (self.cx, self.cy) } else { (0, 0) }
    }

    /// Dernière image copiée (rien tant que la capture n'est pas active).
    pub fn frame(&self) -> Option<(u64, Arc<Frame>)> {
        self.frame.clone().filter(|_| self.active)
    }

    /// Espace de couleur de l'image (`source_space` de `game_capture_render`).
    pub fn color_space(&self) -> ColorSpace {
        self.space
    }

    /// `get_hooked`
    pub fn hooked(&self) -> Option<&Hooked> {
        self.hooked.as_ref().filter(|_| self.capturing)
    }

    /// Le curseur se dessine (`config.cursor && !cursor_hidden`).
    pub fn cursor_shown(&self) -> bool {
        self.cfg.cursor && !self.cursor_hidden && self.active
    }

    /// `game_capture_render_cursor` : coin haut gauche du curseur dans
    /// l'image.
    pub fn cursor_pos(&self) -> Option<(i32, i32)> {
        #[cfg(windows)]
        {
            let (cx, cy) = self.hook.hook_size();
            if cx == 0 || cy == 0 {
                return None;
            }
            let (x, y) = self.hook.client_origin();
            self.cursor.draw_pos(-x, -y, cx as i32, cy as i32)
        }
        #[cfg(not(windows))]
        None
    }

    /// `stop_capture`
    fn stop_capture(&mut self) {
        #[cfg(windows)]
        self.hook.stop();
        self.frame = None;
        if self.active {
            self.info("capture stopped");
        }
        if self.capturing {
            self.capturing = false;
            self.hooked = None;
        }
        self.wait_for_target_startup = false;
        self.active = false;
        if self.retrying > 0 {
            self.retrying -= 1;
        }
    }

    /// `game_capture_tick`. `fps` : images par seconde de la vidéo
    /// (`frame_interval`).
    pub fn tick(&mut self, showing: bool, seconds: f32, fps: (u32, u32)) {
        self.fps = fps;
        #[cfg(windows)]
        self.tick_windows(showing, seconds);
        #[cfg(not(windows))]
        let _ = (showing, seconds);
    }

    #[cfg(windows)]
    fn tick_windows(&mut self, showing: bool, seconds: f32) {
        let mut deactivate = std::mem::take(&mut self.deactivate_hook);
        let activate_now = std::mem::take(&mut self.activate_hook_now);
        if activate_now {
            let hwnd = self.hotkey_window.unwrap_or(0);
            match imp::window_info(hwnd) {
                Some(info) => {
                    self.target = Some(info);
                    self.priority = 0;
                    self.retry_time = 10.0 * hook_rate_to_float(self.cfg.hook_rate);
                    self.activate_hook = true;
                }
                None => deactivate = false,
            }
        } else if deactivate {
            self.activate_hook = false;
        }

        if !showing {
            if self.showing {
                if self.active {
                    self.stop_capture();
                }
                self.showing = false;
            }
            return;
        } else if !self.showing {
            self.retry_time = 10.0 * hook_rate_to_float(self.cfg.hook_rate);
        }

        if self.hook.stop_signalled() {
            log::debug!("[game-capture: '{}'] hook stop signal received", self.name);
            self.stop_capture();
        }
        if self.active && deactivate {
            self.stop_capture();
        }
        if self.active {
            self.hook.open_ready();
        }
        if let Some(code) = self.hook.injector_done() {
            if code != 0 {
                self.warn(&format!("inject process failed: {}", code as i32));
                self.error_acquiring = true;
            } else if !self.capturing {
                self.retry_interval = ERROR_RETRY_INTERVAL * hook_rate_to_float(self.cfg.hook_rate);
                self.stop_capture();
            }
        }
        if self.hook.ready_signalled() {
            log::debug!("[game-capture: '{}'] capture initializing!", self.name);
            let result = self.hook.init_capture_data(&self.name);
            if result == imp::CaptureResult::Success {
                self.capturing = self.start_capture();
            } else {
                log::debug!("[game-capture: '{}'] init_capture_data failed", self.name);
            }
            if self.capturing {
                let window = self.hook.window();
                let (title, class, executable) = if self.cfg.mode == Mode::Any {
                    let i = imp::window_info(window).unwrap_or_default();
                    (i.title, i.class, i.exe)
                } else {
                    let t = self.target.clone().unwrap_or_default();
                    (t.title, t.class, t.exe)
                };
                self.hooked = Some(Hooked { title, class, executable, window });
            }
            if result != imp::CaptureResult::Retry && !self.capturing {
                self.retry_interval = ERROR_RETRY_INTERVAL * hook_rate_to_float(self.cfg.hook_rate);
                self.stop_capture();
            }
        }

        self.retry_time += seconds;
        if !self.active {
            if !self.error_acquiring
                && self.retry_time > self.retry_interval
                && (self.cfg.mode == Mode::Any || self.activate_hook)
            {
                self.try_hook();
                self.retry_time = 0.0;
            }
        } else if !self.hook.capture_valid() {
            self.info("capture window no longer exists, terminating capture");
            self.stop_capture();
        } else {
            if self.capturing
                && let Some(f) = self.hook.copy_texture()
            {
                self.serial += 1;
                self.frame = Some((self.serial, Arc::new(f)));
            }
            if self.cfg.cursor {
                self.cursor_check_time += seconds;
                if self.cursor_check_time >= 0.1 {
                    self.cursor_hidden = !self.hook.target_in_foreground();
                    self.cursor_check_time = 0.0;
                }
                self.cursor.capture();
            }
            self.fps_reset_time += seconds;
            if self.fps_reset_time >= self.retry_interval {
                self.hook.reset_frame_interval(self.fps, self.cfg.limit_framerate);
                self.fps_reset_time = 0.0;
            }
        }
        if !self.showing {
            self.showing = true;
        }
    }

    /// `start_capture`
    #[cfg(windows)]
    fn start_capture(&mut self) -> bool {
        log::debug!("[game-capture: '{}'] Starting capture", self.name);
        let (major, minor) = self.hook.hook_version();
        if major > HOOK_VER_MAJOR {
            self.warn(&format!(
                "cannot initialize hook, DLL hook version is {major}.{minor}, current plugin hook major version is {HOOK_VER_MAJOR}.{HOOK_VER_MINOR}"
            ));
            return false;
        }
        let memory = self.hook.is_memory();
        match self.hook.init_texture(memory, self.cfg.is_10a2_2100pq) {
            Ok((cx, cy, space)) => {
                self.cx = cx;
                self.cy = cy;
                self.space = space;
                self.info(if memory { "memory capture successful" } else { "shared texture capture successful" });
                true
            }
            Err(msg) => {
                self.warn(&msg);
                false
            }
        }
    }

    /// `try_hook`
    #[cfg(windows)]
    fn try_hook(&mut self) {
        let next = if self.cfg.mode == Mode::Any { self.get_fullscreen_window() } else { self.get_selected_window() };
        let Some(next) = next else {
            self.active = false;
            return;
        };
        let (thread_id, process_id) = imp::window_thread_process(next);
        // Jamais ce programme (projecteur).
        if process_id == std::process::id() {
            return;
        }
        if thread_id == 0 && process_id != 0 {
            return;
        }
        if process_id == 0 {
            self.warn(&format!("error acquiring, failed to get window thread/process ids: {}", imp::last_error()));
            self.error_acquiring = true;
            return;
        }
        if !self.init_hook(next, thread_id, process_id) {
            self.stop_capture();
        }
    }

    /// `get_fullscreen_window`
    #[cfg(windows)]
    fn get_fullscreen_window(&mut self) -> Option<isize> {
        match imp::fullscreen_foreground() {
            Some(Some(w)) => self.setup_window(w),
            Some(None) => {
                self.wait_for_target_startup = true;
                None
            }
            None => None,
        }
    }

    /// `get_selected_window`
    #[cfg(windows)]
    fn get_selected_window(&mut self) -> Option<isize> {
        let window = self.target.as_ref().and_then(|t| {
            if t.class.eq_ignore_ascii_case("dwm") {
                imp::find_window_class(&t.class)
            } else {
                crate::wincap::find_window(crate::capture::SearchMode::IncludeMinimized, self.priority, t)
            }
        });
        match window {
            Some(w) => self.setup_window(w),
            None => {
                self.wait_for_target_startup = true;
                None
            }
        }
    }

    /// `setup_window` : un processus pas encore accroché a le temps de
    /// démarrer.
    #[cfg(windows)]
    fn setup_window(&mut self, window: isize) -> Option<isize> {
        let (_, pid) = imp::window_thread_process(window);
        if imp::hook_restart_exists(pid) {
            self.wait_for_target_startup = false;
        }
        if self.wait_for_target_startup {
            self.retry_interval = 3.0 * hook_rate_to_float(self.cfg.hook_rate);
            self.wait_for_target_startup = false;
            None
        } else {
            Some(window)
        }
    }

    /// `init_hook`
    #[cfg(windows)]
    fn init_hook(&mut self, window: isize, thread_id: u32, process_id: u32) -> bool {
        let exe = imp::window_info(window).map(|i| i.exe);
        if let Some(e) = &exe {
            if self.cfg.mode == Mode::Any {
                self.info(&format!("attempting to hook fullscreen process: {e}"));
            } else {
                self.info(&format!("attempting to hook process: {e}"));
            }
            if is_blacklisted_exe(e) {
                self.info(&format!("cannot capture {e} due to being blacklisted"));
                return false;
            }
        }
        if imp::thread_is_suspended(process_id, thread_id) {
            return false;
        }
        let exe_name = self.target.as_ref().map(|t| t.exe.clone()).unwrap_or_default();
        let anticheat = self.cfg.anticheat_hook;
        let offsets = offsets(&self.files);
        let ok = self.hook.init(imp::InitArgs {
            name: &self.name,
            files: &self.files,
            window,
            thread_id,
            process_id,
            exe: &exe_name,
            anticheat,
            offsets,
            force_shmem: self.cfg.force_shmem,
            capture_overlays: self.cfg.capture_overlays,
            limit_framerate: self.cfg.limit_framerate,
            fps: self.fps,
            retrying: &mut self.retrying,
        });
        if !ok {
            return false;
        }
        self.active = true;
        self.retrying = 0;
        true
    }
}

impl Drop for GameCapture {
    /// `game_capture_destroy`
    fn drop(&mut self) {
        self.stop_capture();
    }
}

#[cfg(windows)]
mod imp;

/// Fenêtre de jeu d'essai : D3D11, rendue d'une couleur unie, présentée en
/// boucle (le crochet d'OBS s'accroche à `IDXGISwapChain::Present`).
pub mod test_game {
    /// Variable d'environnement : `titre|RRGGBB`.
    pub const ENV: &str = "OBS_RS_JEU_D_ESSAI";
    pub const CLASS: &str = "ObsRsJeuDEssai";

    /// Dans l'enfant : la fenêtre, 20 s au plus.
    #[cfg(windows)]
    pub fn run_child() {
        if let Ok(spec) = std::env::var(ENV) {
            super::imp::test_game(&spec, CLASS);
        }
    }

    #[cfg(not(windows))]
    pub fn run_child() {}

    /// Dans le parent : relance le binaire de test sur `test_name`.
    pub fn spawn(test_name: &str, title: &str, rgb: u32) -> std::io::Result<std::process::Child> {
        std::process::Command::new(std::env::current_exe()?)
            .args(["--exact", test_name, "--nocapture", "--test-threads=1"])
            .env(ENV, format!("{title}|{rgb:06X}"))
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adresses_du_crochet() {
        let text = "[d3d8]\npresent=0x0\n[d3d9]\npresent=0x61c40\npresent_ex=0x1c6f0\npresent_swap=0x80a90\nd3d9_clsoff=0x4030\nis_d3d9ex_clsoff=0x55a0\n[dxgi]\npresent=0x84c0\npresent1=0x89a0\nresize=0x37a20\nrelease=0x3a020\n";
        let o = parse_offsets(text).unwrap();
        assert_eq!(o.d3d9_present, 0x61c40);
        assert_eq!(o.d3d9_is_d3d9ex_clsoff, 0x55a0);
        assert_eq!(
            (o.dxgi_present, o.dxgi_present1, o.dxgi_resize, o.dxgi2_release),
            (0x84c0, 0x89a0, 0x37a20, 0x3a020)
        );
        assert_eq!(str_to_u64("12abc"), 12);
        assert!(parse_offsets("").is_none());
    }

    #[test]
    fn exe_refuses_et_reglages() {
        assert!(is_blacklisted_exe("Discord.exe"));
        assert!(is_blacklisted_exe("explorer.EXE"));
        assert!(!is_blacklisted_exe("game.exe"));
        assert_eq!(hook_rate_to_float(3), 0.1);
        let a = Config { mode: Mode::Window, ..Default::default() };
        let mut b = a.clone();
        b.cursor = true;
        assert!(!b.needs_reset(&a));
        b.force_shmem = true;
        assert!(b.needs_reset(&a));
        let c = Config { mode: Mode::Window, priority: 2, ..Default::default() };
        assert!(c.needs_reset(&a));
        let d = Config { mode: Mode::Any, priority: 2, ..Default::default() };
        assert!(!d.needs_reset(&Config::default()));
    }

    /// `copy_b5g6r5_tex`, `copy_b5g5r5a1_tex` : mêmes valeurs que le SSE.
    #[test]
    fn formats_16_bits() {
        assert_eq!(
            b5g6r5_to_bgra(0xFFFF),
            0xFF00_0000 | (((0xF800 + 0x300) << 8) | ((0x7E0 + 8) << 5) | ((0x1F << 3) + 3))
        );
        assert_eq!(b5g6r5_to_bgra(0), 0xFF00_0000 | 0x30000 | 0x100 | 3);
        assert_eq!(b5g5r5a1_to_bgra(0x8000) >> 24, 0xFF);
        assert_eq!(b5g5r5a1_to_bgra(0x7FFF) >> 24, 0);
        let f = convert(&0x001Fu16.to_le_bytes(), 2, 1, 1, Format::B5G6R5, false, false).unwrap();
        let Pixels::Rgba8(px) = f.pixels else { panic!() };
        assert_eq!(px, vec![3, 1, 0xFB, 0xFF]);
    }

    #[test]
    fn conversions() {
        // BGRX : alpha forcé, image retournée.
        let src = [1u8, 2, 3, 0, 4, 5, 6, 0];
        let f = convert(&src, 4, 1, 2, Format::Bgrx, true, false).unwrap();
        let Pixels::Rgba8(px) = f.pixels else { panic!() };
        assert_eq!(px, vec![6, 5, 4, 255, 3, 2, 1, 255]);
        // Pas assez de données.
        assert!(convert(&src, 4, 2, 2, Format::Bgra, false, false).is_none());
        assert_eq!(f32_to_f16(1.0), 0x3C00);
        assert_eq!(f32_to_f16(-2.0), 0xC000);
        assert_eq!(f32_to_f16(65504.0), 0x7BFF);
        assert_eq!(f32_to_f16(1e6), 0x7C00);
        assert_eq!(f32_to_f16(0.000_061_035_156), 0x0400);
        assert!((pq_to_nits(0.508_078) - 100.0).abs() < 0.5);
    }

    /// Vrai crochet d'OBS sur une fenêtre D3D11 d'essai : injection directe
    /// (texture partagée), aide d'injection « anti-triche »
    /// (`SetWindowsHookEx`), puis copie en mémoire partagée.
    #[cfg(windows)]
    #[test]
    fn jeu_d3d11_accroche() {
        test_game::run_child();
        if std::env::var_os(test_game::ENV).is_some() {
            return;
        }
        let dir = PathBuf::from(r"C:\Program Files\obs-studio\data\obs-plugins\win-capture");
        if !dir.join("graphics-hook64.dll").is_file() {
            eprintln!("OBS absent : essai sauté");
            return;
        }
        let exe = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().into_owned();
        for (k, (rgb, anticheat, shmem)) in
            [(0x3366CC, false, false), (0xCC6633, true, false), (0x22AA44, false, true)].into_iter().enumerate()
        {
            let title = format!("Jeu d'essai obs-rs {k}");
            let mut child = test_game::spawn("gamecap::tests::jeu_d3d11_accroche", &title, rgb).unwrap();
            let mut gc = GameCapture::new("Essai", Files::new(&dir));
            gc.update(Config {
                mode: Mode::Window,
                window: Some(WindowInfo { title: title.clone(), class: test_game::CLASS.into(), exe: exe.clone() }),
                window_set: true,
                priority: 1,
                anticheat_hook: anticheat,
                force_shmem: shmem,
                hook_rate: 3,
                ..Default::default()
            });
            let end = std::time::Instant::now() + std::time::Duration::from_secs(15);
            let mut got = None;
            while std::time::Instant::now() < end {
                gc.tick(true, 0.05, (60, 1));
                if let Some((_, f)) = gc.frame()
                    && let Pixels::Rgba8(px) = &f.pixels
                {
                    let i = ((f.height / 2 * f.width + f.width / 2) * 4) as usize;
                    let p = [px[i], px[i + 1], px[i + 2], px[i + 3]];
                    if p[..3] == [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8] {
                        got = Some((f.width, f.height, p));
                        break;
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            let hooked = gc.hooked().cloned();
            drop(gc);
            let _ = child.kill();
            let _ = child.wait();
            let (w, h, p) = got.unwrap_or_else(|| panic!("variante {k} : aucune image du jeu"));
            assert!(w > 100 && h > 100, "{w}×{h}");
            assert_eq!(p[3], 255);
            let hooked = hooked.expect("signal hooked");
            assert_eq!(hooked.title, title);
            assert_eq!(hooked.class, test_game::CLASS);
        }
    }
}
