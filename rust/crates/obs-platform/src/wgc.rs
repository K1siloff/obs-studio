//! Capture par Windows.Graphics.Capture (`winrt-capture.cpp` de
//! libobs-winrt) : un écran (« Moderne » de la capture d'écran) ou une
//! fenêtre, éventuellement réduite à sa zone cliente.
//!
//! Le pool d'images est « free-threaded » : `FrameArrived` réveille le fil
//! de la capture, qui copie l'image dans une texture lisible par le
//! processeur et la publie comme le duplicateur DXGI. Comme dans le C, un
//! format qui change (écran passé en HDR ou en SDR) ou l'élément fermé
//! rendent la capture inactive : la source la libère et réessaie.

use crate::screen::{ColorSpace, Frame, MonitorDesc, Shared, State, lock};
use std::sync::{Arc, Condvar, Mutex};

/// Ce que la capture vise.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// `monitor_id` des réglages de la capture d'écran.
    Monitor(String),
    /// Fenêtre (`HWND`).
    Window(isize),
}

/// Options de `winrt_capture_init_internal`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    pub cursor: bool,
    pub force_sdr: bool,
    /// Zone cliente seulement (fenêtre).
    pub client_area: bool,
    /// `MinUpdateInterval` : la moitié de l'intervalle d'une image
    /// (`calculate_min_interval`), en centaines de nanosecondes ; 0 sans.
    pub min_interval_hns: i64,
}

/// `calculate_min_interval`
pub fn min_interval_hns(fps_num: u32, fps_den: u32) -> i64 {
    if fps_num == 0 {
        return 0;
    }
    ((fps_den as u128 * 10_000_000 / fps_num as u128) / 2) as i64
}

/// `struct winrt_capture`
#[derive(Clone)]
pub struct Wgc(Arc<Shared>);

impl Wgc {
    /// `winrt_capture_init_monitor` / `_window` ; `None` si WGC refuse.
    pub fn open(target: &Target, opts: Options) -> Option<Self> {
        imp::start(target, opts).map(Self)
    }

    /// Dernière image et son numéro (la taille est celle de la texture,
    /// zone cliente comprise).
    pub fn frame(&self) -> (u64, Option<Arc<Frame>>) {
        let mut st = lock(&self.0.state);
        st.taken = true;
        self.0.cv.notify_all();
        (st.serial, st.frame.clone())
    }

    /// `winrt_capture_active` faux : élément fermé, format changé.
    pub fn active(&self) -> bool {
        !lock(&self.0.state).lost
    }

    /// `winrt_capture_get_color_space`
    pub fn color_space(&self) -> ColorSpace {
        if self.0.wgc_f16 { ColorSpace::Extended709 } else { ColorSpace::Srgb }
    }

    /// `winrt_capture_show_cursor`
    pub fn show_cursor(&self, visible: bool) {
        lock(&self.0.state).cursor = Some(visible);
        self.0.cv.notify_all();
    }
}

/// `winrt_capture_supported` : contrat universel 8 (Windows 10 1903).
pub fn supported() -> bool {
    imp::supported()
}

/// `winrt_capture_cursor_toggle_supported`
pub fn cursor_toggle_supported() -> bool {
    imp::cursor_toggle_supported()
}

/// `get_client_box` (calcul seul) : zone cliente dans la texture d'une
/// fenêtre de `width × height`, d'après l'origine de la zone cliente
/// (`upper_left`), le cadre étendu de la fenêtre (`window_left`,
/// `window_top`) et la taille de la zone cliente.
pub fn client_box(
    width: u32,
    height: u32,
    upper_left: (i32, i32),
    window_left_top: (i32, i32),
    client: (i32, i32),
) -> Option<(u32, u32, u32, u32)> {
    let left = if upper_left.0 > window_left_top.0 { (upper_left.0 - window_left_top.0) as u32 } else { 0 };
    let top = if upper_left.1 > window_left_top.1 { (upper_left.1 - window_left_top.1) as u32 } else { 0 };
    let tw = if width > left { (width - left).min(client.0 as u32) } else { 1 };
    let th = if height > top { (height - top).min(client.1 as u32) } else { 1 };
    let (right, bottom) = (left + tw, top + th);
    (right <= width && bottom <= height).then_some((left, top, right, bottom))
}

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::screen::{Pixels, bgra_to_rgba, worker_step};
    use windows::Foundation::Metadata::ApiInformation;
    use windows::Foundation::{TimeSpan, TypedEventHandler};
    use windows::Graphics::Capture::{
        Direct3D11CaptureFramePool, GraphicsCaptureAccess, GraphicsCaptureAccessKind, GraphicsCaptureItem,
        GraphicsCaptureSession,
    };
    use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
    use windows::Graphics::DirectX::DirectXPixelFormat;
    use windows::Graphics::SizeInt32;
    use windows::Win32::Foundation::{HMODULE, HWND};
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
        D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device,
        ID3D11DeviceContext, ID3D11Texture2D,
    };
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM,
        DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC,
    };
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIDevice, IDXGIFactory1, IDXGIOutput6};
    use windows::Win32::Graphics::Gdi::HMONITOR;
    use windows::Win32::System::WinRT::Direct3D11::{
        CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
    };
    use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
    use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
    use windows::core::{HSTRING, Interface};
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
    use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetClientRect, IsIconic};

    const SESSION: &str = "Windows.Graphics.Capture.GraphicsCaptureSession";

    pub(super) fn supported() -> bool {
        ApiInformation::IsApiContractPresentByMajor(&HSTRING::from("Windows.Foundation.UniversalApiContract"), 8)
            .unwrap_or(false)
    }

    pub(super) fn cursor_toggle_supported() -> bool {
        ApiInformation::IsPropertyPresent(&HSTRING::from(SESSION), &HSTRING::from("IsCursorCaptureEnabled"))
            .unwrap_or(false)
    }

    fn border_toggle_supported() -> bool {
        ApiInformation::IsPropertyPresent(&HSTRING::from(SESSION), &HSTRING::from("IsBorderRequired")).unwrap_or(false)
    }

    /// `gs_is_monitor_hdr` (`GetMonitorColorInfo`, gardé par écran tant
    /// que la fabrique DXGI reste à jour).
    fn monitor_is_hdr(monitor: HMONITOR) -> bool {
        struct Cache {
            factory: Option<IDXGIFactory1>,
            list: Vec<(usize, bool)>,
        }
        // SAFETY : la fabrique n'est utilisée que sous le verrou.
        unsafe impl Send for Cache {}
        static CACHE: Mutex<Cache> = Mutex::new(Cache { factory: None, list: Vec::new() });
        let mut c = lock(&CACHE);
        // SAFETY : appels COM ordinaires.
        unsafe {
            if !c.factory.as_ref().is_some_and(|f| f.IsCurrent().as_bool()) {
                c.factory = CreateDXGIFactory1().ok();
                c.list.clear();
            }
            let key = monitor.0 as usize;
            if let Some(&(_, hdr)) = c.list.iter().find(|(m, _)| *m == key) {
                return hdr;
            }
            let Some(factory) = c.factory.clone() else { return false };
            let mut a = 0;
            while let Ok(adapter) = factory.EnumAdapters1(a) {
                let mut o = 0;
                while let Ok(output) = adapter.EnumOutputs(o) {
                    if let Ok(d1) = output.cast::<IDXGIOutput6>().and_then(|o6| o6.GetDesc1())
                        && d1.Monitor == monitor
                    {
                        let hdr = d1.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
                        c.list.push((key, hdr));
                        return hdr;
                    }
                    o += 1;
                }
                a += 1;
            }
            false
        }
    }

    /// `get_pixel_format`
    fn pixel_format(window: Option<HWND>, monitor: Option<HMONITOR>, force_sdr: bool) -> DXGI_FORMAT {
        if force_sdr {
            return DXGI_FORMAT_B8G8R8A8_UNORM;
        }
        let monitor = match window {
            // SAFETY : une fenêtre fermée donne l'écran le plus proche.
            Some(w) => Some(HMONITOR(unsafe { MonitorFromWindow(w.0, MONITOR_DEFAULTTONEAREST) })),
            None => monitor,
        };
        match monitor {
            Some(m) if !m.0.is_null() && monitor_is_hdr(m) => DXGI_FORMAT_R16G16B16A16_FLOAT,
            _ => DXGI_FORMAT_B8G8R8A8_UNORM,
        }
    }

    /// `get_client_box`
    fn get_client_box(window: HWND, width: u32, height: u32) -> Option<D3D11_BOX> {
        let hwnd = window.0;
        // SAFETY : structures locales remplies par l'API.
        unsafe {
            let mut client = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            let mut win = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            let mut ul = POINT { x: 0, y: 0 };
            let ok = IsIconic(hwnd) == 0
                && GetClientRect(hwnd, &mut client) != 0
                && IsIconic(hwnd) == 0
                && client.right > 0
                && client.bottom > 0
                && DwmGetWindowAttribute(
                    hwnd,
                    DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                    &mut win as *mut RECT as *mut _,
                    size_of::<RECT>() as u32,
                ) == 0
                && ClientToScreen(hwnd, &mut ul) != 0;
            if !ok {
                return None;
            }
            let (left, top, right, bottom) =
                client_box(width, height, (ul.x, ul.y), (win.left, win.top), (client.right, client.bottom))?;
            Some(D3D11_BOX { left, top, front: 0, right, bottom, back: 1 })
        }
    }

    struct Cap {
        window: Option<HWND>,
        monitor: Option<HMONITOR>,
        client_area: bool,
        force_sdr: bool,
        format: DXGI_FORMAT,
        cursor_toggle: bool,
        cursor_visible: bool,
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        rt_device: IDirect3DDevice,
        pool: Direct3D11CaptureFramePool,
        session: GraphicsCaptureSession,
        _item: GraphicsCaptureItem,
        last_size: SizeInt32,
        staging: Option<(ID3D11Texture2D, u32, u32)>,
        arrived: Arc<(Mutex<bool>, Condvar)>,
    }

    impl Drop for Cap {
        /// `winrt_capture_free`
        fn drop(&mut self) {
            let _ = self.pool.Close();
            let _ = self.session.Close();
        }
    }

    fn init(target: &Target, opts: Options) -> windows::core::Result<Cap> {
        let (window, monitor) = match target {
            Target::Window(h) => (Some(HWND(*h as *mut _)), None),
            Target::Monitor(id) => {
                let (m, _) = crate::screen::imp::find_monitor(id).ok_or_else(windows::core::Error::empty)?;
                (None, Some(HMONITOR(m)))
            }
        };
        // SAFETY : appels COM et WinRT ordinaires ; les pointeurs de sortie
        // sont des `Option` locales.
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
            let mut device: Option<ID3D11Device> = None;
            let mut context: Option<ID3D11DeviceContext> = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let (device, context) =
                (device.ok_or_else(windows::core::Error::empty)?, context.ok_or_else(windows::core::Error::empty)?);
            let dxgi: IDXGIDevice = device.cast()?;
            let rt_device: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?.cast()?;
            let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
            let item: GraphicsCaptureItem = match (window, monitor) {
                (Some(w), _) => interop.CreateForWindow(w)?,
                (None, Some(m)) => interop.CreateForMonitor(m)?,
                _ => return Err(windows::core::Error::empty()),
            };
            let size = item.Size()?;
            let format = pixel_format(window, monitor, opts.force_sdr);
            let pool =
                Direct3D11CaptureFramePool::CreateFreeThreaded(&rt_device, DirectXPixelFormat(format.0), 2, size)?;
            let session = pool.CreateCaptureSession(&item)?;
            if opts.min_interval_hns > 0
                && ApiInformation::IsPropertyPresent(&HSTRING::from(SESSION), &HSTRING::from("MinUpdateInterval"))
                    .unwrap_or(false)
            {
                let _ = session.SetMinUpdateInterval(TimeSpan { Duration: opts.min_interval_hns });
            }
            if border_toggle_supported() {
                if let Ok(op) = GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless) {
                    let _ = op.join();
                }
                let _ = session.SetIsBorderRequired(false);
            }
            // Le curseur de WGC seulement si on peut le couper.
            let cursor_toggle = cursor_toggle_supported();
            if cursor_toggle {
                session.SetIsCursorCaptureEnabled(opts.cursor)?;
            }
            let arrived = Arc::new((Mutex::new(false), Condvar::new()));
            let a = arrived.clone();
            pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
                *lock(&a.0) = true;
                a.1.notify_all();
                Ok(())
            }))?;
            session.StartCapture()?;
            Ok(Cap {
                window,
                monitor,
                client_area: opts.client_area && window.is_some(),
                force_sdr: opts.force_sdr,
                format,
                cursor_toggle: opts.cursor && cursor_toggle,
                cursor_visible: opts.cursor,
                device,
                context,
                rt_device,
                pool,
                session,
                _item: item,
                last_size: size,
                staging: None,
                arrived,
            })
        }
    }

    /// `on_frame_arrived` : `Ok(None)` sans image nouvelle, `Err` quand la
    /// capture devient inactive (format changé).
    fn acquire(c: &mut Cap) -> Result<Option<Frame>, ()> {
        {
            let (m, cv) = &*c.arrived;
            let mut got = lock(m);
            if !*got {
                got = cv.wait_timeout(got, std::time::Duration::from_millis(50)).unwrap_or_else(|e| e.into_inner()).0;
            }
            if !*got {
                return Ok(None);
            }
            *got = false;
        }
        let Ok(frame) = c.pool.TryGetNextFrame() else { return Ok(None) };
        let out = process(c, &frame);
        let _ = frame.Close();
        out
    }

    fn process(c: &mut Cap, frame: &windows::Graphics::Capture::Direct3D11CaptureFrame) -> Result<Option<Frame>, ()> {
        // SAFETY : appels COM ordinaires ; la texture de transfert est lue
        // entre `Map` et `Unmap`, dans les limites de `RowPitch × Height`.
        unsafe {
            let content = frame.ContentSize().map_err(|_| ())?;
            let surface = frame.Surface().map_err(|_| ())?;
            let tex: ID3D11Texture2D =
                surface.cast::<IDirect3DDxgiInterfaceAccess>().and_then(|a| a.GetInterface()).map_err(|_| ())?;
            // `GetDesc`, car `ContentSize` n'est pas fiable.
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut desc);
            if desc.Format != pixel_format(c.window, c.monitor, c.force_sdr) {
                return Err(());
            }
            let mut out = None;
            let bx = match (c.client_area, c.window) {
                (true, Some(w)) => get_client_box(w, desc.Width, desc.Height).map(Some),
                _ => Some(None),
            };
            if let Some(bx) = bx {
                let (w, h) = match bx {
                    Some(b) => (b.right - b.left, b.bottom - b.top),
                    None => (desc.Width, desc.Height),
                };
                if !c.staging.as_ref().is_some_and(|(_, sw, sh)| (*sw, *sh) == (w, h)) {
                    let sd = D3D11_TEXTURE2D_DESC {
                        Width: w,
                        Height: h,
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
                    c.device.CreateTexture2D(&sd, None, Some(&mut st)).map_err(|_| ())?;
                    c.staging = st.map(|t| (t, w, h));
                }
                let Some((staging, _, _)) = c.staging.as_ref() else { return Err(()) };
                match bx {
                    Some(b) => c.context.CopySubresourceRegion(staging, 0, 0, 0, 0, &tex, 0, Some(&b)),
                    None => c.context.CopyResource(staging, &tex),
                }
                let mut map = D3D11_MAPPED_SUBRESOURCE::default();
                c.context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut map)).map_err(|_| ())?;
                let pitch = map.RowPitch as usize;
                let src = std::slice::from_raw_parts(map.pData as *const u8, pitch * h as usize);
                let pixels = if desc.Format == DXGI_FORMAT_R16G16B16A16_FLOAT {
                    let row = w as usize * 8;
                    let mut px = vec![0u8; row * h as usize];
                    for y in 0..h as usize {
                        px[y * row..(y + 1) * row].copy_from_slice(&src[y * pitch..y * pitch + row]);
                    }
                    Pixels::Rgba16F(px)
                } else {
                    let row = w as usize * 4;
                    let mut px = vec![0u8; row * h as usize];
                    for y in 0..h as usize {
                        bgra_to_rgba(&mut px[y * row..(y + 1) * row], &src[y * pitch..y * pitch + row]);
                    }
                    Pixels::Rgba8(px)
                };
                c.context.Unmap(staging, 0);
                out = Some(Frame { width: w, height: h, pixels });
            }
            if content.Width != c.last_size.Width || content.Height != c.last_size.Height {
                c.format = desc.Format;
                let _ = c.pool.Recreate(&c.rt_device, DirectXPixelFormat(c.format.0), 2, content);
                c.last_size = content;
            }
            Ok(out)
        }
    }

    pub(super) fn start(target: &Target, opts: Options) -> Option<Arc<Shared>> {
        let target = target.clone();
        let (tx, rx) = std::sync::mpsc::channel::<Option<bool>>();
        let (stx, srx) = std::sync::mpsc::channel::<Arc<Shared>>();
        let thread = std::thread::Builder::new()
            .name("obs-rs capture WGC".into())
            .spawn(move || {
                let mut cap = match init(&target, opts) {
                    Ok(c) => c,
                    Err(e) => {
                        log::error!("winrt_capture_init ({:#010X}): {}", e.code().0, e.message());
                        let _ = tx.send(None);
                        return;
                    }
                };
                let _ = tx.send(Some(cap.format == DXGI_FORMAT_R16G16B16A16_FLOAT));
                let Ok(strong) = srx.recv() else { return };
                let shared = Arc::downgrade(&strong);
                drop(strong);
                // `Closed` : l'élément disparaît (fenêtre fermée).
                let closed = Arc::new(std::sync::atomic::AtomicBool::new(false));
                let cl = closed.clone();
                let _ = cap._item.Closed(&TypedEventHandler::new(move |_, _| {
                    cl.store(true, std::sync::atomic::Ordering::Relaxed);
                    Ok(())
                }));
                loop {
                    if let Some(s) = shared.upgrade() {
                        let want = lock(&s.state).cursor.take();
                        if let Some(v) = want
                            && cap.cursor_toggle
                            && cap.cursor_visible != v
                            && cap.session.SetIsCursorCaptureEnabled(v).is_ok()
                        {
                            cap.cursor_visible = v;
                        }
                        if closed.load(std::sync::atomic::Ordering::Relaxed) {
                            lock(&s.state).lost = true;
                            return;
                        }
                    }
                    if !worker_step(&shared, &mut cap, acquire) {
                        return;
                    }
                }
            })
            .ok()?;
        let Ok(Some(f16)) = rx.recv() else {
            let _ = thread.join();
            return None;
        };
        let shared = Arc::new(Shared {
            state: Mutex::new(State::default()),
            cv: Condvar::new(),
            desc: MonitorDesc::default(),
            hdr: false,
            sdr_white_nits: 80.0,
            wgc_f16: f16,
            thread: Mutex::new(Some(thread)),
        });
        let _ = stx.send(shared.clone());
        Some(shared)
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;

    pub(super) fn supported() -> bool {
        false
    }

    pub(super) fn cursor_toggle_supported() -> bool {
        false
    }

    pub(super) fn start(_: &Target, _: Options) -> Option<Arc<Shared>> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `calculate_min_interval` : la moitié d'une image, en 100 ns.
    #[test]
    fn intervalle_minimal() {
        assert_eq!(min_interval_hns(30, 1), 166_666);
        assert_eq!(min_interval_hns(60000, 1001), 83_416);
        assert_eq!(min_interval_hns(0, 1), 0);
    }

    /// `get_client_box` : bord du cadre retiré, zone bornée par la texture.
    #[test]
    fn zone_cliente() {
        // Fenêtre à (100, 50), zone cliente à (108, 81), 800 × 600.
        assert_eq!(client_box(816, 639, (108, 81), (100, 50), (800, 600)), Some((8, 31, 808, 631)));
        // Zone cliente plus grande que la texture restante : bornée.
        assert_eq!(client_box(500, 300, (108, 81), (100, 50), (800, 600)), Some((8, 31, 500, 300)));
        // Origine avant le cadre : 0.
        assert_eq!(client_box(800, 600, (90, 40), (100, 50), (800, 600)), Some((0, 0, 800, 600)));
        // Texture plus petite que le bord : un pixel, hors limites.
        assert_eq!(client_box(4, 4, (108, 81), (100, 50), (800, 600)), None);
    }

    /// Vraie capture WGC de l'écran principal, s'il y en a un.
    #[cfg(windows)]
    #[test]
    fn capture_wgc_de_l_ecran_principal() {
        if !supported() {
            eprintln!("WGC absent : test sauté");
            return;
        }
        crate::screen::per_monitor_dpi();
        let Some(m) = crate::capture::monitors().into_iter().find(|m| m.primary) else {
            eprintln!("pas d'écran : test sauté");
            return;
        };
        let opts = Options { cursor: false, force_sdr: false, client_area: false, min_interval_hns: 0 };
        let Some(c) = Wgc::open(&Target::Monitor(m.id.clone()), opts) else {
            eprintln!("WGC refusé (session sans bureau ?) : test sauté");
            return;
        };
        let t0 = std::time::Instant::now();
        let frame = loop {
            if let (_, Some(f)) = c.frame() {
                break f;
            }
            assert!(c.active(), "capture inactive");
            assert!(t0.elapsed().as_secs() < 5, "pas d'image en 5 s");
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        assert_eq!((frame.width as i32, frame.height as i32), (m.width, m.height));
    }
}
