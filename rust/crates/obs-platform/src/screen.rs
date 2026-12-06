//! Capture d'écran par duplication DXGI (`d3d11-duplicator.cpp` de
//! libobs-d3d11, utilisé par `duplicator-monitor-capture.c`) et capture du
//! curseur (`cursor-capture.c`).
//!
//! Un fil par écran prend les images du bureau (`AcquireNextFrame`), les
//! copie dans une texture lisible par le processeur et les publie ; le
//! moteur vidéo les envoie au GPU. Un même écran capturé par plusieurs
//! sources partage son duplicateur (`instances` de libobs). Le fil attend
//! que l'image publiée ait été prise avant d'en copier une autre, comme
//! libobs qui n'en prend qu'une par image vidéo.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Pixels d'une image du bureau.
#[derive(Debug)]
pub enum Pixels {
    /// `DXGI_FORMAT_B8G8R8A8_UNORM`, remis en RGBA (alpha tel quel : la
    /// source le dessine opaque).
    Rgba8(Vec<u8>),
    /// `DXGI_FORMAT_R16G16B16A16_FLOAT` (bureau HDR) : demi-flottants RGBA
    /// petit-boutistes, linéaires.
    Rgba16F(Vec<u8>),
}

/// Une image du bureau, à la taille de la texture de duplication (écran
/// non tourné).
#[derive(Debug)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub pixels: Pixels,
}

/// `gs_monitor_info` : position sur le bureau et rotation de l'écran.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MonitorDesc {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    /// 0, 90, 180 ou 270.
    pub rot: i32,
}

/// Espace de couleur de la texture (`gs_duplicator_get_color_space`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorSpace {
    /// `GS_CS_SRGB`
    Srgb,
    /// `GS_CS_SRGB_16F`
    Srgb16F,
    /// `GS_CS_709_SCRGB` (écran en HDR).
    Scrgb,
    /// `GS_CS_709_EXTENDED` (capture WGC en FP16).
    Extended709,
}

#[derive(Default)]
pub(crate) struct State {
    pub(crate) frame: Option<Arc<Frame>>,
    pub(crate) serial: u64,
    /// L'image publiée a été prise : le fil peut en copier une autre.
    pub(crate) taken: bool,
    /// `DXGI_ERROR_ACCESS_LOST` ou autre échec (`gs_duplicator_update_frame`
    /// rend faux).
    pub(crate) lost: bool,
    pub(crate) stop: bool,
    /// Curseur demandé à une capture WGC (`winrt_capture_show_cursor`).
    pub(crate) cursor: Option<bool>,
}

pub(crate) struct Shared {
    pub(crate) state: Mutex<State>,
    pub(crate) cv: Condvar,
    pub(crate) desc: MonitorDesc,
    pub(crate) hdr: bool,
    pub(crate) sdr_white_nits: f32,
    /// Capture WGC en `DXGI_FORMAT_R16G16B16A16_FLOAT`.
    pub(crate) wgc_f16: bool,
    pub(crate) thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl Drop for Shared {
    fn drop(&mut self) {
        lock(&self.state).stop = true;
        self.cv.notify_all();
        // Le dernier détenteur peut être le fil lui-même : il ne s'attend pas.
        if let Some(t) = lock(&self.thread).take()
            && t.thread().id() != std::thread::current().id()
        {
            let _ = t.join();
        }
    }
}

/// Duplicateurs ouverts, par identifiant d'écran (`instances`).
static INSTANCES: Mutex<Vec<(String, Weak<Shared>)>> = Mutex::new(Vec::new());

/// `gs_duplicator_t` : la duplication d'un écran.
#[derive(Clone)]
pub struct Duplicator(Arc<Shared>);

impl Duplicator {
    /// `gs_duplicator_create` pour l'écran `monitor_id` (`monitor_id` des
    /// réglages : nom d'interface du périphérique, sinon `\\.\DISPLAYn`) ;
    /// `None` si l'écran n'existe pas ou ne se duplique pas.
    pub fn open(monitor_id: &str) -> Option<Self> {
        let mut list = lock(&INSTANCES);
        list.retain(|(_, w)| w.strong_count() > 0);
        if let Some(s) = list.iter().find(|(id, _)| id == monitor_id).and_then(|(_, w)| w.upgrade()) {
            return Some(Self(s));
        }
        let shared = imp::start(monitor_id)?;
        list.push((monitor_id.to_owned(), Arc::downgrade(&shared)));
        Some(Self(shared))
    }

    pub fn desc(&self) -> MonitorDesc {
        self.0.desc
    }

    /// Dernière image et son numéro ; la prendre laisse le fil copier la
    /// suivante.
    pub fn frame(&self) -> (u64, Option<Arc<Frame>>) {
        let mut st = lock(&self.0.state);
        st.taken = true;
        self.0.cv.notify_all();
        (st.serial, st.frame.clone())
    }

    /// La duplication est perdue (bureau sécurisé, changement de mode) :
    /// la source la libère et réessaie plus tard.
    pub fn lost(&self) -> bool {
        lock(&self.0.state).lost
    }

    /// `gs_duplicator_get_color_space`
    pub fn color_space(&self) -> ColorSpace {
        let st = lock(&self.0.state);
        match st.frame.as_deref().map(|f| &f.pixels) {
            _ if self.0.hdr => ColorSpace::Scrgb,
            Some(Pixels::Rgba16F(_)) => ColorSpace::Srgb16F,
            _ => ColorSpace::Srgb,
        }
    }

    /// `gs_duplicator_get_sdr_white_level` (nits).
    pub fn sdr_white_level(&self) -> f32 {
        self.0.sdr_white_nits
    }
}

/// `enum display_capture_method` une fois choisie.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Dxgi,
    Wgc,
}

/// `choose_method` : 0 Automatique, 1 DXGI, 2 WGC. Sans WGC (Windows
/// avant 1903), DXGI ; en automatique, WGC sur un portable sur batterie à
/// deux adaptateurs (ou plus). La règle « écran hors de l'adaptateur de
/// rendu → WGC » ne s'applique pas : le duplicateur ouvre l'écran sur son
/// propre adaptateur.
pub fn choose_method(method: i64, wgc_supported: bool) -> Method {
    if !wgc_supported {
        return Method::Dxgi;
    }
    match method {
        2 => Method::Wgc,
        0 if imp::on_battery() && imp::adapter_count() >= 2 => Method::Wgc,
        _ => Method::Dxgi,
    }
}

/// `wgc_supported` d'obs-win-capture : Windows 10 1903 (18362) ou plus.
pub fn wgc_supported() -> bool {
    #[cfg(windows)]
    {
        crate::capture::windows_build() >= 18362
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// `gs_get_adapter_count` : adaptateurs DXGI, sans le rendu de base de
/// Microsoft (le test `VendorId != 0x1414 && DeviceId != 0x8c` du C écarte
/// aussi tout adaptateur de ce fabricant ou de ce numéro).
pub fn adapter_count() -> u32 {
    imp::adapter_count()
}

/// Rend le processus conscient du DPI par écran (v2), ce que
/// `DuplicateOutput1` demande ; winit le fait pour l'application.
pub fn per_monitor_dpi() {
    #[cfg(windows)]
    // SAFETY : réglage du processus, sans pointeur.
    unsafe {
        windows_sys::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
            windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
    }
}

/// Technique et multiplicateur d'`opaque.effect` choisis par
/// `duplicator_capture_render` pour une sortie sRGB (`GS_CS_SRGB`) :
/// (`multiplier`, tonemapping).
pub fn render_params(space: ColorSpace, force_sdr: bool, monitor_sdr_white: f32, video_sdr_white: f32) -> (f32, bool) {
    match space {
        ColorSpace::Scrgb if force_sdr => (80.0 / monitor_sdr_white, false),
        ColorSpace::Scrgb | ColorSpace::Extended709 => (80.0 / video_sdr_white, true),
        _ => (1.0, false),
    }
}

/// `BGRA` → `RGBA` d'une ligne.
pub(crate) fn bgra_to_rgba(dst: &mut [u8], src: &[u8]) {
    for (d, s) in dst.as_chunks_mut::<4>().0.iter_mut().zip(src.as_chunks::<4>().0) {
        d[0] = s[2];
        d[1] = s[1];
        d[2] = s[0];
        d[3] = s[3];
    }
}

/// Tour du fil de capture : `false` pour s'arrêter. Tant que l'image
/// publiée n'est pas prise, il attend (100 ms au plus, pour voir l'arrêt).
pub(crate) fn worker_step<D>(
    shared: &Weak<Shared>,
    dup: &mut D,
    acquire: impl Fn(&mut D) -> Result<Option<Frame>, ()>,
) -> bool {
    let Some(s) = shared.upgrade() else { return false };
    {
        let st = lock(&s.state);
        if st.stop {
            return false;
        }
        if st.frame.is_some() && !st.taken {
            let _ = s.cv.wait_timeout(st, std::time::Duration::from_millis(100));
            return true;
        }
    }
    match acquire(dup) {
        Ok(Some(f)) => {
            let mut st = lock(&s.state);
            st.frame = Some(Arc::new(f));
            st.serial += 1;
            st.taken = false;
            true
        }
        Ok(None) => true,
        Err(()) => {
            lock(&s.state).lost = true;
            false
        }
    }
}

// ---------------------------------------------------------------------------
// Curseur

/// `cursor_data` : le curseur, sa position et son image.
#[derive(Debug, Default)]
pub struct CursorCapture {
    current: usize,
    pub visible: bool,
    pub x: i32,
    pub y: i32,
    pub x_hotspot: i32,
    pub y_hotspot: i32,
    pub monochrome: bool,
    /// Image en RGBA (alpha droit) et sa taille.
    pub image: Option<(u32, u32, Vec<u8>)>,
    /// Change à chaque nouvelle image.
    pub serial: u64,
}

impl CursorCapture {
    /// `cursor_capture`
    pub fn capture(&mut self) {
        imp::cursor_capture(self);
    }

    /// `cursor_data_free`
    pub fn free(&mut self) {
        *self = Self::default();
    }

    /// Où `cursor_draw` dessine l'image (coin haut gauche), dans une source
    /// de `width × height` placée en (`x_offset`, `y_offset`) ; `None`
    /// hors de la source ou sans curseur visible.
    pub fn draw_pos(&self, x_offset: i32, y_offset: i32, width: i32, height: i32) -> Option<(i32, i32)> {
        let x = self.x + x_offset;
        let y = self.y + y_offset;
        if x < 0 || x > width || y < 0 || y > height {
            return None;
        }
        (self.visible && self.image.is_some()).then_some((x - self.x_hotspot, y - self.y_hotspot))
    }
}

/// `bit_to_alpha`
fn bit_to_alpha(data: &[u8], pixel: usize, invert: bool) -> u8 {
    let alpha = (data.get(pixel / 8).copied().unwrap_or(0) >> (7 - pixel % 8)) & 1 != 0;
    if invert == alpha { 0xFF } else { 0 }
}

/// `bitmap_has_alpha`
fn bitmap_has_alpha(data: &[u8], num_pixels: usize) -> bool {
    (0..num_pixels).any(|i| data.get(i * 4 + 3).is_some_and(|&a| a != 0))
}

/// `apply_mask` : l'alpha d'une image couleur sans alpha vient du masque.
fn apply_mask(color: &mut [u8], mask: &[u8], width: usize, height: usize, mask_width_bytes: usize) {
    for y in 0..height {
        for x in 0..width {
            let offs = y * (mask_width_bytes * 8) + x;
            if let Some(a) = color.get_mut((y * width + x) * 4 + 3) {
                *a = bit_to_alpha(mask, offs, false);
            }
        }
    }
}

/// `copy_from_mask` : curseur monochrome (masques ET puis OU EXCLUSIF),
/// en BGRA ; `height` est celle du bitmap (deux masques empilés).
fn copy_from_mask(mask: &[u8], width: usize, height: usize, width_bytes: usize) -> Option<(usize, usize, Vec<u8>)> {
    let height = height / 2;
    let pixels = height * width;
    if pixels == 0 {
        return None;
    }
    let bottom = width_bytes * height;
    let mut out = vec![0u8; pixels * 4];
    for i in 0..pixels {
        let and_mask = bit_to_alpha(mask, i, true);
        let xor_mask = bit_to_alpha(mask.get(bottom..).unwrap_or(&[]), i, true);
        let v: u32 = if and_mask == 0 {
            if xor_mask != 0 { 0x00FF_FFFF } else { 0xFF00_0000 }
        } else if xor_mask != 0 {
            0xFFFF_FFFF
        } else {
            0
        };
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    Some((width, height, out))
}

#[cfg(windows)]
pub(crate) mod imp {
    use super::*;
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
        D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device,
        ID3D11DeviceContext, ID3D11Texture2D,
    };
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT,
        DXGI_MODE_ROTATION_ROTATE90, DXGI_MODE_ROTATION_ROTATE180, DXGI_MODE_ROTATION_ROTATE270, DXGI_SAMPLE_DESC,
    };
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO, IDXGIAdapter1,
        IDXGIFactory1, IDXGIOutput, IDXGIOutput1, IDXGIOutput5, IDXGIOutput6, IDXGIOutputDuplication, IDXGIResource,
    };
    use windows::core::Interface;
    use windows_sys::Win32::Devices::Display::{
        DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
        DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SDR_WHITE_LEVEL,
        DISPLAYCONFIG_SOURCE_DEVICE_NAME, DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes,
        QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
    };
    use windows_sys::Win32::Foundation::{LPARAM, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        BITMAP, DISPLAY_DEVICEW, DeleteObject, EnumDisplayDevicesW, EnumDisplayMonitors, GetBitmapBits,
        GetMonitorInfoW, GetObjectW, HBITMAP, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CURSOR_SHOWING, CURSORINFO, CopyIcon, DestroyIcon, EDD_GET_DEVICE_INTERFACE_NAME, GetCursorInfo, GetIconInfo,
        ICONINFO,
    };
    use windows_sys::core::BOOL;

    fn wide(s: &[u16]) -> String {
        let n = s.iter().position(|&c| c == 0).unwrap_or(s.len());
        String::from_utf16_lossy(&s[..n])
    }

    unsafe extern "system" fn collect(handle: HMONITOR, _: HDC, _: *mut RECT, param: LPARAM) -> BOOL {
        // SAFETY : `param` est le `Vec` passé par `find_monitor`.
        let list = unsafe { &mut *(param as *mut Vec<HMONITOR>) };
        list.push(handle);
        1
    }

    /// `find_monitor` : par nom d'interface (`enum_monitor`), sinon par
    /// `szDevice` (`enum_monitor_fallback`) ; l'écran et son `szDevice`.
    pub(crate) fn find_monitor(monitor_id: &str) -> Option<(HMONITOR, Vec<u16>)> {
        let mut handles: Vec<HMONITOR> = Vec::new();
        // SAFETY : le rappel ne vit que pendant l'appel et reçoit `handles`.
        unsafe {
            EnumDisplayMonitors(
                std::ptr::null_mut(),
                std::ptr::null(),
                Some(collect),
                &mut handles as *mut Vec<HMONITOR> as LPARAM,
            )
        };
        let infos: Vec<(HMONITOR, MONITORINFOEXW)> = handles
            .into_iter()
            .filter_map(|h| {
                // SAFETY : structure dimensionnée par `cbSize`.
                unsafe {
                    let mut mi: MONITORINFOEXW = std::mem::zeroed();
                    mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
                    (GetMonitorInfoW(h, &mut mi as *mut MONITORINFOEXW as *mut MONITORINFO) != 0).then_some((h, mi))
                }
            })
            .collect();
        for (h, mi) in &infos {
            // SAFETY : structure dimensionnée par `cb`.
            let id = unsafe {
                let mut dev: DISPLAY_DEVICEW = std::mem::zeroed();
                dev.cb = size_of::<DISPLAY_DEVICEW>() as u32;
                (EnumDisplayDevicesW(mi.szDevice.as_ptr(), 0, &mut dev, EDD_GET_DEVICE_INTERFACE_NAME) != 0)
                    .then(|| wide(&dev.DeviceID))
            };
            if id.as_deref() == Some(monitor_id) {
                return Some((*h, mi.szDevice.to_vec()));
            }
        }
        infos.iter().find(|(_, mi)| wide(&mi.szDevice) == monitor_id).map(|(h, mi)| (*h, mi.szDevice.to_vec()))
    }

    /// `GetSdrMaxNits` : blanc SDR de l'écran (`SDRWhiteLevel` × 80 / 1000),
    /// 80 nits sinon.
    pub(crate) fn sdr_max_nits(device: &[u16]) -> f32 {
        // SAFETY : tableaux dimensionnés par `GetDisplayConfigBufferSizes`,
        // en-têtes remplis comme dans libobs.
        unsafe {
            let (mut np, mut nm) = (0u32, 0u32);
            if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm) != 0 {
                return 80.0;
            }
            let mut paths: Vec<DISPLAYCONFIG_PATH_INFO> = vec![std::mem::zeroed(); np as usize];
            let mut modes: Vec<DISPLAYCONFIG_MODE_INFO> = vec![std::mem::zeroed(); nm as usize];
            if QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut np,
                paths.as_mut_ptr(),
                &mut nm,
                modes.as_mut_ptr(),
                std::ptr::null_mut(),
            ) != 0
            {
                return 80.0;
            }
            let dev = wide(device);
            for path in paths.iter().take(np as usize) {
                let mut source: DISPLAYCONFIG_SOURCE_DEVICE_NAME = std::mem::zeroed();
                source.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
                source.header.size = size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
                source.header.adapterId = path.sourceInfo.adapterId;
                source.header.id = path.sourceInfo.id;
                if DisplayConfigGetDeviceInfo(&mut source.header) == 0 && wide(&source.viewGdiDeviceName) == dev {
                    let mut level: DISPLAYCONFIG_SDR_WHITE_LEVEL = std::mem::zeroed();
                    level.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL;
                    level.header.size = size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>() as u32;
                    level.header.adapterId = path.targetInfo.adapterId;
                    level.header.id = path.targetInfo.id;
                    if DisplayConfigGetDeviceInfo(&mut level.header) == 0 {
                        return ((level.SDRWhiteLevel as u64 * 80) / 1000) as f32;
                    }
                    break;
                }
            }
            80.0
        }
    }

    /// La sortie DXGI de l'écran et son adaptateur, cherchées sur tous les
    /// adaptateurs.
    pub(super) fn adapter_count() -> u32 {
        // SAFETY : appels COM ordinaires.
        unsafe {
            let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else { return 0 };
            let mut count = 0;
            let mut i = 0;
            while let Ok(adapter) = factory.EnumAdapters1(i) {
                if let Ok(d) = adapter.GetDesc1()
                    && d.VendorId != 0x1414
                    && d.DeviceId != 0x8c
                {
                    count += 1;
                }
                i += 1;
            }
            count
        }
    }

    /// `GetSystemPowerStatus` et `BatteryFlag < 128` (une batterie).
    pub(super) fn on_battery() -> bool {
        use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
        // SAFETY : structure locale remplie par l'API.
        unsafe {
            let mut st: SYSTEM_POWER_STATUS = std::mem::zeroed();
            GetSystemPowerStatus(&mut st) != 0 && st.BatteryFlag < 128
        }
    }

    pub(crate) fn find_output(monitor: HMONITOR) -> Option<(IDXGIAdapter1, IDXGIOutput)> {
        // SAFETY : appels COM ordinaires ; les interfaces sont comptées.
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
            let mut a = 0;
            while let Ok(adapter) = factory.EnumAdapters1(a) {
                let mut o = 0;
                while let Ok(output) = adapter.EnumOutputs(o) {
                    if output.GetDesc().is_ok_and(|d| d.Monitor.0 == monitor) {
                        return Some((adapter, output));
                    }
                    o += 1;
                }
                a += 1;
            }
            None
        }
    }

    struct Dup {
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        dup: IDXGIOutputDuplication,
        staging: Option<(ID3D11Texture2D, u32, u32, i32)>,
    }

    /// `gs_duplicator::Start` : `DuplicateOutput1` (BGRA ou FP16) si la
    /// sortie le permet, sinon `DuplicateOutput`.
    fn open(monitor: HMONITOR, device_name: &[u16]) -> Option<(Dup, MonitorDesc, bool, f32)> {
        let (adapter, output) = find_output(monitor)?;
        // SAFETY : appels COM ordinaires ; les pointeurs de sortie sont des
        // `Option` locales.
        unsafe {
            let mut device: Option<ID3D11Device> = None;
            let mut context: Option<ID3D11DeviceContext> = None;
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .ok()?;
            let (device, context) = (device?, context?);
            let desc = output.GetDesc().ok()?;
            let (mut hdr, mut nits) = (false, 80.0);
            let dup = if let Ok(o5) = output.cast::<IDXGIOutput5>() {
                let formats = [DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_B8G8R8A8_UNORM];
                let dup = o5.DuplicateOutput1(&device, 0, &formats).ok()?;
                // `GetMonitorColorInfo`
                if let Ok(d1) = output.cast::<IDXGIOutput6>().and_then(|o6| o6.GetDesc1()) {
                    hdr = d1.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
                    nits = sdr_max_nits(device_name);
                }
                dup
            } else {
                output.cast::<IDXGIOutput1>().ok()?.DuplicateOutput(&device).ok()?
            };
            let r = desc.DesktopCoordinates;
            let rot = match desc.Rotation {
                DXGI_MODE_ROTATION_ROTATE90 => 90,
                DXGI_MODE_ROTATION_ROTATE180 => 180,
                DXGI_MODE_ROTATION_ROTATE270 => 270,
                _ => 0,
            };
            let md = MonitorDesc { x: r.left, y: r.top, width: r.right - r.left, height: r.bottom - r.top, rot };
            Some((Dup { device, context, dup, staging: None }, md, hdr, nits))
        }
    }

    /// Une image : `Ok(None)` si le bureau n'a pas changé, `Err` si la
    /// duplication est perdue.
    fn acquire(d: &mut Dup) -> Result<Option<Frame>, ()> {
        // SAFETY : appels COM ordinaires ; la texture de transfert est lue
        // entre `Map` et `Unmap`, dans les limites de `RowPitch × Height`.
        unsafe {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut res: Option<IDXGIResource> = None;
            match d.dup.AcquireNextFrame(50, &mut info, &mut res) {
                Ok(()) => {}
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(None),
                Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => return Err(()),
                Err(_) => return Err(()),
            }
            // Seul le pointeur a bougé : l'image n'a pas changé.
            if info.LastPresentTime == 0 && d.staging.is_some() {
                let _ = d.dup.ReleaseFrame();
                return Ok(None);
            }
            let Some(tex) = res.and_then(|r| r.cast::<ID3D11Texture2D>().ok()) else {
                let _ = d.dup.ReleaseFrame();
                return Ok(None);
            };
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut desc);
            let fmt = desc.Format.0;
            if !d.staging.as_ref().is_some_and(|(_, w, h, f)| *w == desc.Width && *h == desc.Height && *f == fmt) {
                let sd = D3D11_TEXTURE2D_DESC {
                    Width: desc.Width,
                    Height: desc.Height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: desc.Format,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    MiscFlags: 0,
                };
                let mut st: Option<ID3D11Texture2D> = None;
                if d.device.CreateTexture2D(&sd, None, Some(&mut st)).is_err() {
                    let _ = d.dup.ReleaseFrame();
                    return Err(());
                }
                d.staging = st.map(|t| (t, desc.Width, desc.Height, fmt));
            }
            let Some((staging, w, h, _)) = d.staging.as_ref() else {
                let _ = d.dup.ReleaseFrame();
                return Err(());
            };
            d.context.CopyResource(staging, &tex);
            let _ = d.dup.ReleaseFrame();
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            if d.context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut map)).is_err() {
                return Err(());
            }
            let (w, h) = (*w, *h);
            let pitch = map.RowPitch as usize;
            let src = std::slice::from_raw_parts(map.pData as *const u8, pitch * h as usize);
            let pixels = if fmt == DXGI_FORMAT_R16G16B16A16_FLOAT.0 {
                let row = w as usize * 8;
                let mut out = vec![0u8; row * h as usize];
                for y in 0..h as usize {
                    out[y * row..(y + 1) * row].copy_from_slice(&src[y * pitch..y * pitch + row]);
                }
                Pixels::Rgba16F(out)
            } else {
                let row = w as usize * 4;
                let mut out = vec![0u8; row * h as usize];
                for y in 0..h as usize {
                    bgra_to_rgba(&mut out[y * row..(y + 1) * row], &src[y * pitch..y * pitch + row]);
                }
                Pixels::Rgba8(out)
            };
            d.context.Unmap(staging, 0);
            Ok(Some(Frame { width: w, height: h, pixels }))
        }
    }

    pub(super) fn start(monitor_id: &str) -> Option<Arc<Shared>> {
        let (monitor, device_name) = find_monitor(monitor_id)?;
        let monitor_addr = monitor as usize;
        let (tx, rx) = std::sync::mpsc::channel::<Option<(MonitorDesc, bool, f32)>>();
        let (stx, srx) = std::sync::mpsc::channel::<Arc<Shared>>();
        let thread = std::thread::Builder::new()
            .name("obs-rs duplication d'écran".into())
            .spawn(move || {
                let Some((mut d, desc, hdr, nits)) = open(monitor_addr as HMONITOR, &device_name) else {
                    let _ = tx.send(None);
                    return;
                };
                let _ = tx.send(Some((desc, hdr, nits)));
                // Référence faible seulement : la dernière source fermée
                // arrête le fil.
                let Ok(strong) = srx.recv() else { return };
                let shared = Arc::downgrade(&strong);
                drop(strong);
                while worker_step(&shared, &mut d, acquire) {}
            })
            .ok()?;
        let Ok(Some((desc, hdr, sdr_white_nits))) = rx.recv() else {
            let _ = thread.join();
            return None;
        };
        let shared = Arc::new(Shared {
            state: Mutex::new(State::default()),
            cv: Condvar::new(),
            desc,
            hdr,
            sdr_white_nits,
            wgc_f16: false,
            thread: Mutex::new(Some(thread)),
        });
        let _ = stx.send(shared.clone());
        Some(shared)
    }

    /// `get_bitmap_data`
    fn bitmap_data(hbmp: HBITMAP) -> Option<(BITMAP, Vec<u8>)> {
        // SAFETY : `BITMAP` rempli par `GetObjectW`, tampon de la taille
        // annoncée.
        unsafe {
            let mut bmp: BITMAP = std::mem::zeroed();
            if GetObjectW(hbmp, size_of::<BITMAP>() as i32, &mut bmp as *mut BITMAP as *mut _) == 0 {
                return None;
            }
            let size = (bmp.bmHeight * bmp.bmWidthBytes) as usize;
            if size == 0 {
                return None;
            }
            let mut out = vec![0u8; size];
            GetBitmapBits(hbmp, size as i32, out.as_mut_ptr() as *mut _);
            Some((bmp, out))
        }
    }

    /// `copy_from_color`
    fn copy_from_color(ii: &ICONINFO) -> Option<(usize, usize, Vec<u8>)> {
        let (bmp_color, mut color) = bitmap_data(ii.hbmColor)?;
        if bmp_color.bmBitsPixel < 32 {
            return None;
        }
        if let Some((bmp_mask, mask)) = bitmap_data(ii.hbmMask) {
            let pixels = (bmp_color.bmHeight * bmp_color.bmWidth) as usize;
            if !bitmap_has_alpha(&color, pixels) {
                apply_mask(
                    &mut color,
                    &mask,
                    bmp_mask.bmWidth as usize,
                    bmp_mask.bmHeight as usize,
                    bmp_mask.bmWidthBytes as usize,
                );
            }
        }
        Some((bmp_color.bmWidth as usize, bmp_color.bmHeight as usize, color))
    }

    pub(super) fn cursor_capture(data: &mut CursorCapture) {
        // SAFETY : structures dimensionnées par `cbSize` ; l'icône copiée
        // et ses bitmaps sont libérés comme dans le C.
        unsafe {
            let mut ci: CURSORINFO = std::mem::zeroed();
            ci.cbSize = size_of::<CURSORINFO>() as u32;
            if GetCursorInfo(&mut ci) == 0 {
                data.visible = false;
                return;
            }
            data.x = ci.ptScreenPos.x;
            data.y = ci.ptScreenPos.y;
            if data.current == ci.hCursor as usize {
                return;
            }
            let icon = CopyIcon(ci.hCursor);
            data.visible = cursor_capture_icon(data, icon);
            data.current = ci.hCursor as usize;
            if ci.flags & CURSOR_SHOWING == 0 {
                data.visible = false;
            }
            DestroyIcon(icon);
        }
    }

    /// `cursor_capture_icon`
    fn cursor_capture_icon(data: &mut CursorCapture, icon: windows_sys::Win32::UI::WindowsAndMessaging::HICON) -> bool {
        if icon.is_null() {
            return false;
        }
        // SAFETY : `ICONINFO` rempli par `GetIconInfo`, bitmaps libérés.
        unsafe {
            let mut ii: ICONINFO = std::mem::zeroed();
            if GetIconInfo(icon, &mut ii) == 0 {
                return false;
            }
            let mut monochrome = false;
            let bitmap = copy_from_color(&ii).or_else(|| {
                monochrome = true;
                let (bmp, mask) = bitmap_data(ii.hbmMask)?;
                copy_from_mask(&mask, bmp.bmWidth as usize, bmp.bmHeight as usize, bmp.bmWidthBytes as usize)
            });
            data.monochrome = monochrome;
            if let Some((w, h, mut bgra)) = bitmap {
                for p in bgra.as_chunks_mut::<4>().0 {
                    p.swap(0, 2);
                }
                data.image = Some((w as u32, h as u32, bgra));
                data.serial += 1;
                data.x_hotspot = ii.xHotspot as i32;
                data.y_hotspot = ii.yHotspot as i32;
            }
            DeleteObject(ii.hbmColor);
            DeleteObject(ii.hbmMask);
            data.image.is_some()
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;

    pub(super) fn start(_: &str) -> Option<Arc<Shared>> {
        None
    }

    pub(super) fn adapter_count() -> u32 {
        0
    }

    pub(super) fn on_battery() -> bool {
        false
    }

    pub(super) fn cursor_capture(data: &mut CursorCapture) {
        data.visible = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Masques d'un curseur monochrome 8 × 1 : ET puis OU EXCLUSIF.
    #[test]
    fn curseur_monochrome() {
        // ET : 0b0011_0000, OU EXCLUSIF : 0b0101_0000 (un octet par ligne,
        // largeur de ligne 2 octets).
        let mask = [0b0011_0000u8, 0, 0b0101_0000, 0];
        let (w, h, out) = copy_from_mask(&mask, 8, 2, 2).unwrap();
        assert_eq!((w, h), (8, 1));
        let px = |i: usize| u32::from_le_bytes(out[i * 4..i * 4 + 4].try_into().unwrap());
        // Pixel 0 : ET 0, OU 0 → noir ; 1 : ET 0, OU 1 → blanc (alpha 0) ;
        // 2 : ET 1, OU 0 → transparent ; 3 : ET 1, OU 1 → inversé.
        assert_eq!((px(0), px(1), px(2), px(3)), (0xFF00_0000, 0x00FF_FFFF, 0, 0xFFFF_FFFF));
        assert!(copy_from_mask(&mask, 8, 1, 2).is_none());
    }

    /// `apply_mask` ne sert que sans alpha ; le bit à 1 rend transparent.
    #[test]
    fn masque_d_un_curseur_couleur() {
        let mut color = vec![10u8, 20, 30, 0, 40, 50, 60, 0];
        assert!(!bitmap_has_alpha(&color, 2));
        apply_mask(&mut color, &[0b0100_0000, 0], 2, 1, 2);
        assert_eq!((color[3], color[7]), (0xFF, 0));
        assert!(bitmap_has_alpha(&color, 2));
    }

    /// `cursor_draw` : point chaud retiré, rien hors de la source (bords
    /// compris dedans, comme le C).
    #[test]
    fn position_du_curseur() {
        let c = CursorCapture {
            visible: true,
            x: 2000,
            y: 100,
            x_hotspot: 3,
            y_hotspot: 4,
            image: Some((32, 32, vec![0; 32 * 32 * 4])),
            ..Default::default()
        };
        assert_eq!(c.draw_pos(-1920, 0, 1920, 1080), Some((77, 96)));
        assert_eq!(c.draw_pos(0, 0, 1920, 1080), None);
        assert_eq!(c.draw_pos(-80, -1180, 1920, 1080), None);
        assert_eq!(c.draw_pos(-80, 980, 1920, 1080), Some((1917, 1076)));
        let hidden = CursorCapture { visible: false, ..c };
        assert_eq!(hidden.draw_pos(-1920, 0, 1920, 1080), None);
    }

    /// Choix de `duplicator_capture_render` pour une sortie sRGB.
    #[test]
    fn rendu_hdr_vers_sdr() {
        assert_eq!(render_params(ColorSpace::Srgb, true, 240.0, 300.0), (1.0, false));
        assert_eq!(render_params(ColorSpace::Srgb16F, false, 240.0, 300.0), (1.0, false));
        assert_eq!(render_params(ColorSpace::Scrgb, false, 240.0, 300.0), (80.0 / 300.0, true));
        assert_eq!(render_params(ColorSpace::Scrgb, true, 240.0, 300.0), (80.0 / 240.0, false));
        // WGC : le format FP16 n'est demandé que sans « Forcer le SDR ».
        assert_eq!(render_params(ColorSpace::Extended709, false, 240.0, 300.0), (80.0 / 300.0, true));
    }

    /// Vraie duplication de l'écran principal, s'il y en a un : une image à
    /// la taille de l'écran, partagée entre deux ouvertures.
    #[cfg(windows)]
    #[test]
    fn duplication_de_l_ecran_principal() {
        let Some(m) = crate::capture::monitors().into_iter().find(|m| m.primary) else {
            eprintln!("pas d'écran : test sauté");
            return;
        };
        per_monitor_dpi();
        let Some(d) = Duplicator::open(&m.id) else {
            eprintln!("duplication refusée (session sans bureau ?) : test sauté");
            return;
        };
        let d2 = Duplicator::open(&m.id).unwrap();
        assert!(Arc::ptr_eq(&d.0, &d2.0), "un duplicateur par écran");
        let desc = d.desc();
        assert_eq!((desc.x, desc.y), (m.x, m.y));
        let t0 = std::time::Instant::now();
        let frame = loop {
            if let (_, Some(f)) = d.frame() {
                break f;
            }
            assert!(!d.lost(), "duplication perdue");
            assert!(t0.elapsed().as_secs() < 5, "pas d'image en 5 s");
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        let (w, h) = if desc.rot % 180 == 0 { (desc.width, desc.height) } else { (desc.height, desc.width) };
        assert_eq!((frame.width as i32, frame.height as i32), (w, h));
        let n = match &frame.pixels {
            Pixels::Rgba8(p) => p.len() / 4,
            Pixels::Rgba16F(p) => p.len() / 8,
        };
        assert_eq!(n, (w * h) as usize);
        drop(d2);
        drop(d);
        // Le fil lâche sa référence au plus tard à la fin de son attente.
        let t0 = std::time::Instant::now();
        while !lock(&INSTANCES).iter().all(|(_, w)| w.strong_count() == 0) {
            assert!(t0.elapsed().as_secs() < 2, "duplicateur jamais libéré");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}
