//! Capture de fenêtre : recherche de la fenêtre enregistrée
//! (`ms_find_window`, `ms_find_window_top_level` de `window-helpers.c`) et
//! méthode BitBlt (`dc-capture.c`).
//!
//! BitBlt copie la zone cliente dans une section DIB, comme le mode
//! « compatibilité » d'OBS ; sans lui, OBS passe par une texture GDI du GPU,
//! pour la même image. Le curseur y est dessiné par `DrawIconEx`.

use crate::capture::{SearchMode, WindowInfo};
use crate::screen::{Frame, Pixels};

/// `enum window_capture_method` (méthode retenue).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Method {
    #[default]
    BitBlt,
    Wgc,
    /// Valeur inconnue des réglages : le C la garde, et ni BitBlt ni WGC ne
    /// capturent.
    Other,
}

/// `wgc_partial_match_classes`
const WGC_PARTIAL: [&str; 2] = ["Chrome", "Mozilla"];

/// `wgc_whole_match_classes`
const WGC_WHOLE: [&str; 17] = [
    "ApplicationFrameWindow",
    "Windows.UI.Core.CoreWindow",
    "WinUIDesktopWin32WindowClass",
    "GAMINGSERVICESUI_HOSTING_WINDOW_CLASS",
    "XLMAIN",
    "PPTFrameClass",
    "screenClass",
    "PodiumParent",
    "OpusApp",
    "OMain",
    "Framework::CFrame",
    "rctrl_renwnd32",
    "MSWinPub",
    "OfficeApp-Frame",
    "WindowsWebview2Wrapper",
    "SDL_app",
    "WINDOWSCLIENT",
];

/// `choose_method` de `window-capture.c` : 0 automatique, 1 BitBlt, 2 WGC ;
/// en automatique, WGC pour les navigateurs (classe qui contient
/// « Chrome » ou « Mozilla ») et une liste de classes entières, BitBlt
/// sinon ou sans fenêtre enregistrée.
pub fn choose_method(method: i64, wgc_supported: bool, class: Option<&str>) -> Method {
    if !wgc_supported {
        return Method::BitBlt;
    }
    match method {
        1 => return Method::BitBlt,
        2 => return Method::Wgc,
        0 => {}
        _ => return Method::Other,
    }
    let Some(class) = class else { return Method::BitBlt };
    let lower = class.to_ascii_lowercase();
    if WGC_PARTIAL.iter().any(|c| lower.contains(&c.to_ascii_lowercase()))
        || WGC_WHOLE.iter().any(|c| c.eq_ignore_ascii_case(class))
    {
        Method::Wgc
    } else {
        Method::BitBlt
    }
}

/// `0x7FFFFFFF` : pas de correspondance.
const NO_MATCH: i32 = 0x7FFF_FFFF;

/// `astrcmpi` (en valeur absolue) : 0 si les chaînes sont égales sans tenir
/// compte de la casse ASCII, 1 sinon.
fn cmpi_abs(a: &str, b: &str) -> i32 {
    i32::from(!a.eq_ignore_ascii_case(b))
}

/// `is_generic_class`
fn is_generic_class(class: &str) -> bool {
    let c = class.to_ascii_lowercase();
    ["chrome", "sdl_app"].iter().any(|s| c.contains(s))
}

/// `is_uwp_class`
fn is_uwp_class(class: &str) -> bool {
    class == "Windows.UI.Core.CoreWindow" || class == "WinUIDesktopWin32WindowClass"
}

/// `window_rating` d'une fenêtre (`cur`, `None` sans exécutable lisible)
/// face à la fenêtre voulue : 0 parfait, `0x7FFFFFFF` aucune.
/// `priority` : 0 classe, 1 titre, 2 exécutable.
pub fn window_rating(cur: Option<&WindowInfo>, want: &WindowInfo, priority: i64, uwp: bool, generic: bool) -> i32 {
    let Some(cur) = cur else { return NO_MATCH };
    let class_matches = cmpi_abs(&cur.class, &want.class) == 0;
    let exe_matches = cmpi_abs(&cur.exe, &want.exe) == 0;
    let title_val = cmpi_abs(&cur.title, &want.title);
    let priority = if generic && priority == 0 { 1 } else { priority };
    if uwp {
        // Les fenêtres UWP se cherchent toujours par leur titre.
        if priority == 2 && !exe_matches {
            NO_MATCH
        } else if title_val == 0 {
            0
        } else {
            NO_MATCH
        }
    } else if priority == 0 {
        match class_matches {
            true if !exe_matches => title_val + 0x1000,
            true => title_val,
            false => NO_MATCH,
        }
    } else if priority == 1 {
        if title_val == 0 { 0 } else { NO_MATCH }
    } else if priority == 2 {
        if exe_matches { title_val } else { NO_MATCH }
    } else {
        NO_MATCH
    }
}

/// `ms_find_window` : la fenêtre la mieux notée, dans l'ordre de la liste
/// d'OBS.
pub fn find_window(mode: SearchMode, priority: i64, want: &WindowInfo) -> Option<isize> {
    imp::find_window(mode, priority, want, false)
}

/// `ms_find_window_top_level` (WGC) : par `EnumWindows`, sans les fenêtres
/// masquées par DWM.
pub fn find_window_top_level(mode: SearchMode, priority: i64, want: &WindowInfo) -> Option<isize> {
    imp::find_window(mode, priority, want, true)
}

/// `IsWindow`
pub fn is_window(hwnd: isize) -> bool {
    imp::is_window(hwnd)
}

/// `IsIconic`
pub fn is_iconic(hwnd: isize) -> bool {
    imp::is_iconic(hwnd)
}

/// `IsWindowVisible`
pub fn is_visible(hwnd: isize) -> bool {
    imp::is_visible(hwnd)
}

/// Taille de la zone cliente, lue dans le contexte DPI de la fenêtre
/// (`GetWindowDpiAwarenessContext` puis `GetClientRect`).
pub fn client_size(hwnd: isize) -> (i32, i32) {
    imp::client_size(hwnd)
}

/// Le curseur est caché dans la capture : la fenêtre au premier plan
/// appartient à un autre processus que la fenêtre capturée.
pub fn cursor_hidden(hwnd: isize) -> bool {
    imp::cursor_hidden(hwnd)
}

/// `struct dc_capture`
pub struct DcCapture {
    pub width: u32,
    pub height: u32,
    capture_cursor: bool,
    /// `cursor_hidden` : fenêtre d'un autre processus au premier plan.
    pub cursor_hidden: bool,
    /// `valid` : la section DIB existe.
    pub valid: bool,
    serial: u64,
    dib: Option<imp::Dib>,
}

impl DcCapture {
    /// `dc_capture_init` (position 0, 0).
    pub fn new(width: u32, height: u32, cursor: bool) -> Self {
        let dib = imp::Dib::new(width, height);
        Self { width, height, capture_cursor: cursor, cursor_hidden: false, valid: dib.is_some(), serial: 0, dib }
    }

    /// `dc_capture_capture` : la zone cliente, le curseur par-dessus ;
    /// l'image et son numéro.
    pub fn capture(&mut self, hwnd: isize) -> Option<(u64, Frame)> {
        let dib = self.dib.as_mut()?;
        // `wc_tick` copie dans le contexte DPI de la fenêtre.
        let (cursor, hidden) = (self.capture_cursor, self.cursor_hidden);
        let rgba = imp::with_window_dpi(hwnd, || dib.capture(hwnd, cursor, hidden))?;
        self.serial += 1;
        Some((self.serial, Frame { width: self.width, height: self.height, pixels: Pixels::Rgba8(rgba) }))
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::capture::imp::{Walk, cloaked, valid, window_class, window_exe, window_title};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, ClientToScreen, CreateCompatibleDC, CreateDIBSection,
        DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetDC, HBITMAP, HDC, HGDIOBJ, ReleaseDC, SRCCOPY,
        SelectObject,
    };
    use windows_sys::Win32::UI::HiDpi::{GetWindowDpiAwarenessContext, SetThreadDpiAwarenessContext};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CURSOR_SHOWING, CURSORINFO, CopyIcon, DI_NORMAL, DestroyIcon, DrawIconEx, EnumWindows, GetClientRect,
        GetCursorInfo, GetForegroundWindow, GetIconInfo, GetWindowThreadProcessId, ICONINFO, IsIconic, IsWindow,
        IsWindowVisible,
    };
    use windows_sys::core::BOOL;

    fn info(hwnd: HWND) -> Option<WindowInfo> {
        let exe = window_exe(hwnd)?;
        Some(WindowInfo { title: window_title(hwnd), class: window_class(hwnd), exe })
    }

    struct TopLevel<'a> {
        mode: SearchMode,
        priority: i64,
        want: &'a WindowInfo,
        uwp: bool,
        generic: bool,
        best: HWND,
        best_rating: i32,
    }

    /// `enum_windows_proc`
    unsafe extern "system" fn enum_proc(window: HWND, param: LPARAM) -> BOOL {
        // SAFETY : `param` est le `TopLevel` passé par `find_window`.
        let d = unsafe { &mut *(param as *mut TopLevel<'_>) };
        if !valid(window, d.mode) || cloaked(window) {
            return 1;
        }
        let rating = window_rating(info(window).as_ref(), d.want, d.priority, d.uwp, d.generic);
        if rating < d.best_rating {
            d.best_rating = rating;
            d.best = window;
        }
        BOOL::from(rating > 0)
    }

    pub(super) fn find_window(mode: SearchMode, priority: i64, want: &WindowInfo, top_level: bool) -> Option<isize> {
        let uwp = is_uwp_class(&want.class);
        let generic = is_generic_class(&want.class);
        if top_level {
            let mut d =
                TopLevel { mode, priority, want, uwp, generic, best: std::ptr::null_mut(), best_rating: NO_MATCH };
            // SAFETY : le rappel ne vit que pendant l'appel et reçoit `d`.
            unsafe { EnumWindows(Some(enum_proc), &mut d as *mut TopLevel<'_> as LPARAM) };
            return (!d.best.is_null()).then_some(d.best as isize);
        }
        let mut walk = Walk { mode, parent: std::ptr::null_mut(), use_findwindowex: false };
        let mut window = walk.first();
        let (mut best, mut best_rating) = (std::ptr::null_mut(), NO_MATCH);
        let mut guard = 0;
        while !window.is_null() && guard < 10_000 {
            guard += 1;
            let rating = window_rating(info(window).as_ref(), want, priority, uwp, generic);
            if rating < best_rating {
                best_rating = rating;
                best = window;
                if rating == 0 {
                    break;
                }
            }
            window = walk.next(window);
        }
        (!best.is_null()).then_some(best as isize)
    }

    pub(super) fn is_window(hwnd: isize) -> bool {
        // SAFETY : un handle quelconque est accepté.
        hwnd != 0 && unsafe { IsWindow(hwnd as HWND) } != 0
    }

    pub(super) fn is_iconic(hwnd: isize) -> bool {
        // SAFETY : idem.
        unsafe { IsIconic(hwnd as HWND) != 0 }
    }

    pub(super) fn is_visible(hwnd: isize) -> bool {
        // SAFETY : idem.
        unsafe { IsWindowVisible(hwnd as HWND) != 0 }
    }

    /// `f` dans le contexte DPI de la fenêtre, puis celui d'avant.
    pub(super) fn with_window_dpi<R>(hwnd: isize, f: impl FnOnce() -> R) -> R {
        // SAFETY : contextes rendus par Windows, restaurés après `f`.
        let previous = unsafe {
            let ctx = GetWindowDpiAwarenessContext(hwnd as HWND);
            if ctx.is_null() { std::ptr::null_mut() } else { SetThreadDpiAwarenessContext(ctx) }
        };
        let r = f();
        if !previous.is_null() {
            // SAFETY : contexte rendu plus haut.
            unsafe { SetThreadDpiAwarenessContext(previous) };
        }
        r
    }

    pub(super) fn client_size(hwnd: isize) -> (i32, i32) {
        with_window_dpi(hwnd, || {
            let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            // SAFETY : `rect` local.
            unsafe { GetClientRect(hwnd as HWND, &mut rect) };
            (rect.right - rect.left, rect.bottom - rect.top)
        })
    }

    pub(super) fn cursor_hidden(hwnd: isize) -> bool {
        // SAFETY : identifiants de processus dans des u32 locaux.
        unsafe {
            let (mut fg, mut target) = (0u32, 0u32);
            if GetWindowThreadProcessId(GetForegroundWindow(), &mut fg) == 0 {
                fg = 0;
            }
            if GetWindowThreadProcessId(hwnd as HWND, &mut target) == 0 {
                target = 0;
            }
            fg != 0 && target != 0 && fg != target
        }
    }

    /// Section DIB 32 bits de haut en bas et son DC.
    pub(crate) struct Dib {
        hdc: HDC,
        bmp: HBITMAP,
        old: HGDIOBJ,
        bits: *mut u8,
        width: u32,
        height: u32,
    }

    // SAFETY : le DC et la section ne servent qu'au fil qui tient la capture.
    unsafe impl Send for Dib {}

    impl Dib {
        pub(crate) fn new(width: u32, height: u32) -> Option<Self> {
            if width == 0 || height == 0 {
                return None;
            }
            // SAFETY : en-tête rempli comme dans le C ; le DC et le bitmap
            // sont libérés dans `drop` ou ici en cas d'échec.
            unsafe {
                let mut bi: BITMAPINFO = std::mem::zeroed();
                bi.bmiHeader = BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width as i32,
                    // Négatif : lignes de haut en bas (le C retourne l'image).
                    biHeight: -(height as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..std::mem::zeroed()
                };
                let hdc = CreateCompatibleDC(std::ptr::null_mut());
                if hdc.is_null() {
                    return None;
                }
                let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
                let bmp = CreateDIBSection(hdc, &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
                if bmp.is_null() || bits.is_null() {
                    DeleteDC(hdc);
                    return None;
                }
                let old = SelectObject(hdc, bmp);
                Some(Self { hdc, bmp, old, bits: bits.cast(), width, height })
            }
        }

        pub(crate) fn capture(&mut self, hwnd: isize, cursor: bool, cursor_hidden: bool) -> Option<Vec<u8>> {
            let window = hwnd as HWND;
            // SAFETY : DC de la fenêtre le temps de la copie ; la section
            // fait `width × height × 4` octets.
            unsafe {
                let mut ci: CURSORINFO = std::mem::zeroed();
                ci.cbSize = size_of::<CURSORINFO>() as u32;
                let cursor_captured = cursor && GetCursorInfo(&mut ci) != 0;
                let target = GetDC(window);
                BitBlt(self.hdc, 0, 0, self.width as i32, self.height as i32, target, 0, 0, SRCCOPY);
                // Comme le C : `ReleaseDC(NULL, …)`.
                ReleaseDC(std::ptr::null_mut(), target);
                if cursor_captured && !cursor_hidden {
                    draw_cursor(self.hdc, window, &ci);
                }
                GdiFlush();
                let n = self.width as usize * self.height as usize * 4;
                let src = std::slice::from_raw_parts(self.bits, n);
                let mut out = vec![0u8; n];
                crate::screen::bgra_to_rgba(&mut out, src);
                Some(out)
            }
        }
    }

    impl Drop for Dib {
        /// `dc_capture_free`
        fn drop(&mut self) {
            // SAFETY : objets créés dans `new`.
            unsafe {
                SelectObject(self.hdc, self.old);
                DeleteDC(self.hdc);
                DeleteObject(self.bmp);
            }
        }
    }

    /// `draw_cursor` de `dc-capture.c`.
    unsafe fn draw_cursor(hdc: HDC, window: HWND, ci: &CURSORINFO) {
        if ci.flags & CURSOR_SHOWING == 0 {
            return;
        }
        // SAFETY : icône copiée puis détruite, bitmaps libérés.
        unsafe {
            let icon = CopyIcon(ci.hCursor);
            if icon.is_null() {
                return;
            }
            let mut ii: ICONINFO = std::mem::zeroed();
            if GetIconInfo(icon, &mut ii) != 0 {
                let mut win_pos = POINT { x: 0, y: 0 };
                if !window.is_null() {
                    ClientToScreen(window, &mut win_pos);
                }
                let x = ci.ptScreenPos.x - ii.xHotspot as i32 - win_pos.x;
                let y = ci.ptScreenPos.y - ii.yHotspot as i32 - win_pos.y;
                DrawIconEx(hdc, x, y, icon, 0, 0, 0, std::ptr::null_mut(), DI_NORMAL);
                DeleteObject(ii.hbmColor);
                DeleteObject(ii.hbmMask);
            }
            DestroyIcon(icon);
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;

    pub(super) fn find_window(_: SearchMode, _: i64, _: &WindowInfo, _: bool) -> Option<isize> {
        None
    }
    pub(super) fn is_window(_: isize) -> bool {
        false
    }
    pub(super) fn is_iconic(_: isize) -> bool {
        false
    }
    pub(super) fn is_visible(_: isize) -> bool {
        false
    }
    pub(super) fn client_size(_: isize) -> (i32, i32) {
        (0, 0)
    }
    pub(super) fn cursor_hidden(_: isize) -> bool {
        false
    }
    pub(super) fn with_window_dpi<R>(_: isize, f: impl FnOnce() -> R) -> R {
        f()
    }

    pub(crate) struct Dib;

    impl Dib {
        pub(crate) fn new(_: u32, _: u32) -> Option<Self> {
            None
        }
        pub(crate) fn capture(&mut self, _: isize, _: bool, _: bool) -> Option<Vec<u8>> {
            None
        }
    }
}

/// Fenêtre d'essai ouverte par un processus enfant (OBS ne capture pas les
/// fenêtres de son propre processus) : petite, sans activation, d'une
/// couleur unie. Sert aux tests de la capture de fenêtre.
#[doc(hidden)]
pub mod test_window {
    /// Variable d'environnement qui demande la fenêtre au processus de
    /// test enfant : `titre|RRGGBB`, puis `|fréquence` pour qu'il joue un
    /// son très faible (−66 dB).
    pub const ENV: &str = "OBS_RS_FENETRE_D_ESSAI";
    /// Classe de la fenêtre.
    pub const CLASS: &str = "ObsRsFenetreDEssai";

    /// Dans l'enfant : ouvre la fenêtre et la garde 15 s au plus.
    #[cfg(windows)]
    pub fn run_child() {
        use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
        use windows_sys::Win32::Graphics::Gdi::CreateSolidBrush;
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, RegisterClassW,
            SW_SHOWNOACTIVATE, ShowWindow, TranslateMessage, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOPMOST,
            WS_OVERLAPPEDWINDOW,
        };
        let Ok(spec) = std::env::var(ENV) else { return };
        let mut parts = spec.split('|');
        let title = parts.next().unwrap_or_default();
        let color = parts.next().unwrap_or("00FF00");
        if let Some(freq) = parts.next().and_then(|f| f.parse::<f32>().ok()) {
            std::thread::spawn(move || crate::appaudio::test_tone::play(freq, 0.0005, 14.0));
        }
        let rgb = u32::from_str_radix(color, 16).unwrap_or(0x00FF00);
        // COLORREF : 0x00BBGGRR.
        let colorref = ((rgb & 0xFF) << 16) | (rgb & 0xFF00) | ((rgb >> 16) & 0xFF);
        unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            // SAFETY : traitement par défaut.
            unsafe { DefWindowProcW(h, m, w, l) }
        }
        let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        let class = wide(CLASS);
        let title = wide(title);
        // SAFETY : classe et fenêtre de ce processus, boucle de messages
        // locale.
        unsafe {
            let inst = GetModuleHandleW(std::ptr::null());
            let wc = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: inst,
                lpszClassName: class.as_ptr(),
                hbrBackground: CreateSolidBrush(colorref),
                ..std::mem::zeroed()
            };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                class.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPEDWINDOW,
                40,
                40,
                240,
                180,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                inst,
                std::ptr::null(),
            );
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let end = std::time::Instant::now() + std::time::Duration::from_secs(15);
            let mut msg: MSG = std::mem::zeroed();
            while std::time::Instant::now() < end {
                while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
    }

    #[cfg(not(windows))]
    pub fn run_child() {}

    /// Dans le parent : relance le binaire de test sur `test_name` (qui
    /// appelle [`run_child`]) avec la fenêtre demandée.
    pub fn spawn(test_name: &str, title: &str, rgb: u32) -> std::io::Result<std::process::Child> {
        launch(test_name, format!("{title}|{rgb:06X}"))
    }

    /// Même chose, la fenêtre jouant un son de `freq` Hz.
    pub fn spawn_with_tone(test_name: &str, title: &str, rgb: u32, freq: u32) -> std::io::Result<std::process::Child> {
        launch(test_name, format!("{title}|{rgb:06X}|{freq}"))
    }

    fn launch(test_name: &str, spec: String) -> std::io::Result<std::process::Child> {
        std::process::Command::new(std::env::current_exe()?)
            .args(["--exact", test_name, "--nocapture", "--test-threads=1"])
            .env(ENV, spec)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(title: &str, class: &str, exe: &str) -> WindowInfo {
        WindowInfo { title: title.into(), class: class.into(), exe: exe.into() }
    }

    /// `window_rating` : classe d'abord (titre départage, autre
    /// exécutable +0x1000), titre seul, exécutable ; UWP par titre ; classes
    /// génériques par titre.
    #[test]
    fn notes_des_fenetres() {
        let want = w("Partie", "JeuClasse", "jeu.exe");
        assert_eq!(window_rating(Some(&w("partie", "jeuclasse", "JEU.EXE")), &want, 0, false, false), 0);
        assert_eq!(window_rating(Some(&w("Menu", "JeuClasse", "jeu.exe")), &want, 0, false, false), 1);
        assert_eq!(window_rating(Some(&w("Partie", "JeuClasse", "autre.exe")), &want, 0, false, false), 0x1000);
        assert_eq!(window_rating(Some(&w("Partie", "Autre", "jeu.exe")), &want, 0, false, false), NO_MATCH);
        assert_eq!(window_rating(Some(&w("Partie", "Autre", "autre.exe")), &want, 1, false, false), 0);
        assert_eq!(window_rating(Some(&w("Menu", "JeuClasse", "jeu.exe")), &want, 1, false, false), NO_MATCH);
        assert_eq!(window_rating(Some(&w("Menu", "Autre", "jeu.exe")), &want, 2, false, false), 1);
        assert_eq!(window_rating(Some(&w("Partie", "JeuClasse", "autre.exe")), &want, 2, false, false), NO_MATCH);
        // Classe générique : le titre décide même en priorité « classe ».
        let chrome = w("Onglet", "Chrome_WidgetWin_1", "chrome.exe");
        assert!(is_generic_class(&chrome.class) && is_generic_class("sdl_APP"));
        assert_eq!(
            window_rating(Some(&w("Autre", "Chrome_WidgetWin_1", "chrome.exe")), &chrome, 0, false, true),
            NO_MATCH
        );
        // UWP : titre, et exécutable exigé en priorité 2.
        assert_eq!(window_rating(Some(&w("Calc", "X", "a.exe")), &w("Calc", "", "b.exe"), 0, true, false), 0);
        assert_eq!(window_rating(Some(&w("Calc", "X", "a.exe")), &w("Calc", "", "b.exe"), 2, true, false), NO_MATCH);
        assert_eq!(window_rating(None, &want, 1, false, false), NO_MATCH);
        assert!(is_uwp_class("Windows.UI.Core.CoreWindow") && !is_uwp_class("windows.ui.core.corewindow"));
    }

    /// `choose_method` : BitBlt sans WGC ; navigateurs et classes listées
    /// en WGC ; le choix manuel gardé.
    #[test]
    fn methode_des_fenetres() {
        assert_eq!(choose_method(2, false, Some("Chrome_WidgetWin_1")), Method::BitBlt);
        assert_eq!(choose_method(0, true, Some("Chrome_WidgetWin_1")), Method::Wgc);
        assert_eq!(choose_method(0, true, Some("MozillaWindowClass")), Method::Wgc);
        assert_eq!(choose_method(0, true, Some("xlmain")), Method::Wgc);
        assert_eq!(choose_method(0, true, Some("Notepad")), Method::BitBlt);
        assert_eq!(choose_method(0, true, None), Method::BitBlt);
        assert_eq!(choose_method(1, true, Some("Chrome")), Method::BitBlt);
        assert_eq!(choose_method(2, true, Some("Notepad")), Method::Wgc);
        assert_eq!(choose_method(7, true, Some("Chrome")), Method::Other);
    }

    /// Processus enfant de `capture_d_une_vraie_fenetre`.
    #[test]
    fn fenetre_d_essai_enfant() {
        test_window::run_child();
    }

    /// Vraie fenêtre d'un autre processus : retrouvée par classe, titre et
    /// exécutable, puis copiée par BitBlt (couleur de fond, taille de la
    /// zone cliente).
    #[cfg(windows)]
    #[test]
    fn capture_d_une_vraie_fenetre() {
        if std::env::var(test_window::ENV).is_ok() {
            return;
        }
        crate::screen::per_monitor_dpi();
        let title = format!("obs-rs essai BitBlt {}", std::process::id());
        let Ok(mut child) = test_window::spawn("wincap::tests::fenetre_d_essai_enfant", &title, 0x1EC850) else {
            eprintln!("processus enfant impossible : test sauté");
            return;
        };
        let exe = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().into_owned();
        let want = WindowInfo { title: title.clone(), class: test_window::CLASS.into(), exe };
        // Par le titre d'abord : un autre test peut ouvrir au même moment
        // une fenêtre de même classe et même exécutable, que la recherche
        // par classe rendrait tant que celle-ci n'existe pas.
        let t0 = std::time::Instant::now();
        let hwnd = loop {
            if let Some(h) = find_window_top_level(SearchMode::IncludeMinimized, 1, &want) {
                break h;
            }
            if t0.elapsed().as_secs() >= 10 {
                let _ = child.kill();
                panic!("fenêtre d'essai introuvable");
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        };
        // Par la classe : même classe et même exécutable départagés par le
        // titre exact (note 0).
        assert_eq!(find_window(SearchMode::IncludeMinimized, 0, &want), Some(hwnd));
        assert!(is_window(hwnd) && is_visible(hwnd) && !is_iconic(hwnd));
        // Le temps que la fenêtre se peigne.
        std::thread::sleep(std::time::Duration::from_millis(300));
        let (cw, ch) = client_size(hwnd);
        assert!(cw > 0 && ch > 0);
        let mut dc = DcCapture::new(cw as u32, ch as u32, false);
        assert!(dc.valid);
        let (_, f) = dc.capture(hwnd).unwrap();
        let _ = child.kill();
        let Pixels::Rgba8(px) = &f.pixels else { unreachable!() };
        let i = ((f.height / 2 * f.width + f.width / 2) * 4) as usize;
        assert_eq!(&px[i..i + 3], &[0x1E, 0xC8, 0x50], "fond de la fenêtre");
    }
}
