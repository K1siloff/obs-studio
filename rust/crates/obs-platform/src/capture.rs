//! Fenêtres et écrans à capturer, comme `window-helpers.c` (liste des
//! fenêtres de `ms_fill_window_list`, chaîne `titre:classe:exe`) et
//! `duplicator-monitor-capture.c` (liste des écrans et leur nom réel).

/// Une fenêtre telle qu'OBS la décrit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowInfo {
    pub title: String,
    pub class: String,
    pub exe: String,
}

/// `window_search_mode`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchMode {
    IncludeMinimized,
    ExcludeMinimized,
}

/// `encode_dstr`
fn encode(s: &str) -> String {
    s.replace('#', "#22").replace(':', "#3A")
}

/// `decode_str`
fn decode(s: &str) -> String {
    s.replace("#3A", ":").replace("#22", "#")
}

impl WindowInfo {
    /// Valeur enregistrée dans les réglages (`titre:classe:exe`, encodés).
    pub fn encoded(&self) -> String {
        format!("{}:{}:{}", encode(&self.title), encode(&self.class), encode(&self.exe))
    }

    /// Texte de la liste : `[exe]: titre`.
    pub fn description(&self) -> String {
        format!("[{}]: {}", self.exe, self.title)
    }

    /// `ms_build_window_strings` : `None` s'il manque une des trois parties
    /// (`strlist_split` garde les parties vides).
    pub fn decode(value: &str) -> Option<Self> {
        let mut parts = value.split(':');
        let (t, c, e) = (parts.next()?, parts.next()?, parts.next()?);
        Some(Self { title: decode(t), class: decode(c), exe: decode(e) })
    }
}

/// Exécutables internes de Windows, écartés de la liste.
const INTERNAL_EXACT: [&str; 15] = [
    "startmenuexperiencehost.exe",
    "applicationframehost.exe",
    "peopleexperiencehost.exe",
    "shellexperiencehost.exe",
    "microsoft.notes.exe",
    "systemsettings.exe",
    "textinputhost.exe",
    "searchapp.exe",
    "video.ui.exe",
    "searchui.exe",
    "lockapp.exe",
    "cortana.exe",
    "gamebar.exe",
    "tabtip.exe",
    "time.exe",
];

/// `is_microsoft_internal_window_exe`
pub fn is_internal_exe(exe: &str) -> bool {
    let low = exe.to_ascii_lowercase();
    INTERNAL_EXACT.contains(&low.as_str()) || low.starts_with("windowsinternal")
}

/// Un écran, pour la capture d'écran.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonitorInfo {
    /// Valeur enregistrée (`monitor_id`) : nom d'interface du périphérique,
    /// sinon `\\.\DISPLAYn`.
    pub id: String,
    /// Nom du périphérique d'affichage (`szDevice`, `\\.\DISPLAYn`), que
    /// Qt donne comme nom d'écran.
    pub device: String,
    /// Nom réel (« DELL U2719D »), ou `[OBS: Unknown]`.
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub primary: bool,
}

impl MonitorInfo {
    /// `enum_monitor_props` : `nom: LxH @ x,y`, puis le libellé de l'écran
    /// principal.
    pub fn description(&self, primary_label: &str) -> String {
        let mut d = format!("{}: {}x{} @ {},{}", self.name, self.width, self.height, self.x, self.y);
        if self.primary {
            d.push_str(&format!(" ({primary_label})"));
        }
        d
    }
}

#[cfg(windows)]
pub(crate) mod imp {
    use super::{MonitorInfo, SearchMode, WindowInfo, is_internal_exe};
    use windows_sys::Win32::Devices::Display::{
        DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, DISPLAYCONFIG_MODE_INFO,
        DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME,
        DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
    };
    use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    use windows_sys::Win32::Graphics::Gdi::{
        DISPLAY_DEVICEW, EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
        MONITORINFOEXW,
    };
    use windows_sys::Win32::System::ProcessStatus::K32GetProcessImageFileNameW;
    use windows_sys::Win32::System::Threading::{GetCurrentProcessId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, GW_CHILD, GW_HWNDNEXT, GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetClientRect, GetDesktopWindow,
        GetWindow, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
        IsWindowVisible, WS_CHILD, WS_EX_TOOLWINDOW,
    };
    use windows_sys::core::BOOL;

    /// `EDD_GET_DEVICE_INTERFACE_NAME`
    const EDD_GET_DEVICE_INTERFACE_NAME: u32 = 1;
    /// `MONITORINFOF_PRIMARY`
    const MONITORINFOF_PRIMARY: u32 = 1;

    fn wide(buf: &[u16]) -> String {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end])
    }

    /// `ms_get_window_exe` : `None` pour une fenêtre de ce processus.
    pub(crate) fn window_exe(hwnd: HWND) -> Option<String> {
        let mut id = 0u32;
        // SAFETY : `hwnd` vient de l'énumération ; `id` est un u32 valide.
        unsafe { GetWindowThreadProcessId(hwnd, &mut id) };
        // SAFETY : sans argument.
        if id == unsafe { GetCurrentProcessId() } {
            return None;
        }
        // SAFETY : drapeau d'accès et identifiant ; le handle est fermé plus bas.
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id) };
        let mut name = None;
        if !process.is_null() {
            let mut buf = [0u16; 260];
            // SAFETY : tampon de 260 caractères, taille passée.
            let n = unsafe { K32GetProcessImageFileNameW(process, buf.as_mut_ptr(), buf.len() as u32) };
            if n > 0 {
                let path = wide(&buf[..n as usize]);
                name = path.rsplit_once('\\').map(|(_, exe)| exe.to_owned());
            }
            // SAFETY : handle ouvert ci-dessus.
            unsafe { CloseHandle(process) };
        }
        Some(name.unwrap_or_else(|| "unknown".to_owned()))
    }

    /// `ms_get_window_title`
    pub(crate) fn window_title(hwnd: HWND) -> String {
        // SAFETY : `hwnd` vient de l'énumération.
        let len = unsafe { GetWindowTextLengthW(hwnd) };
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; len as usize + 1];
        // SAFETY : tampon de `len + 1` caractères, taille passée.
        let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        if n > 0 { wide(&buf) } else { String::new() }
    }

    /// `ms_get_window_class`
    pub(crate) fn window_class(hwnd: HWND) -> String {
        let mut buf = [0u16; 256];
        // SAFETY : tampon de 256 caractères, taille passée.
        let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        if n > 0 { wide(&buf) } else { String::new() }
    }

    pub(crate) fn cloaked(hwnd: HWND) -> bool {
        let mut c = 0u32;
        // SAFETY : `c` reçoit un DWORD, taille passée.
        let hr = unsafe {
            DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as u32, (&mut c as *mut u32).cast(), size_of::<u32>() as u32)
        };
        hr >= 0 && c != 0
    }

    /// `check_window_valid`
    pub(crate) fn valid(hwnd: HWND, mode: SearchMode) -> bool {
        if hwnd.is_null() {
            return false;
        }
        // SAFETY : handles de fenêtre de l'énumération, `rect` local.
        unsafe {
            let exclude = mode == SearchMode::ExcludeMinimized;
            if IsWindowVisible(hwnd) == 0 || (exclude && (IsIconic(hwnd) != 0 || cloaked(hwnd))) {
                return false;
            }
            let mut rect: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rect);
            let styles = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
            let ex_styles = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            if ex_styles & WS_EX_TOOLWINDOW != 0 || styles & WS_CHILD != 0 {
                return false;
            }
            !(exclude && (rect.bottom == 0 || rect.right == 0))
        }
    }

    /// `ms_is_uwp_window`
    fn is_uwp(hwnd: HWND) -> bool {
        let c = window_class(hwnd);
        c == "ApplicationFrameWindow" || c == "WinUIDesktopWin32WindowClass"
    }

    /// `ms_get_uwp_actual_window`
    fn uwp_actual(parent: HWND) -> HWND {
        let mut parent_id = 0u32;
        // SAFETY : handles de l'énumération, identifiants locaux.
        unsafe {
            GetWindowThreadProcessId(parent, &mut parent_id);
            let mut child = FindWindowExW(parent, std::ptr::null_mut(), std::ptr::null(), std::ptr::null());
            while !child.is_null() {
                let mut child_id = 0u32;
                GetWindowThreadProcessId(child, &mut child_id);
                if child_id != parent_id {
                    return child;
                }
                child = FindWindowExW(parent, child, std::ptr::null(), std::ptr::null());
            }
        }
        std::ptr::null_mut()
    }

    pub(crate) struct Walk {
        pub(crate) mode: SearchMode,
        pub(crate) parent: HWND,
        pub(crate) use_findwindowex: bool,
    }

    impl Walk {
        fn step(&self, w: HWND) -> HWND {
            // SAFETY : énumération de fenêtres du bureau.
            unsafe {
                if self.use_findwindowex {
                    FindWindowExW(GetDesktopWindow(), w, std::ptr::null(), std::ptr::null())
                } else {
                    GetWindow(w, GW_HWNDNEXT)
                }
            }
        }

        /// `next_window`
        pub(crate) fn next(&mut self, mut window: HWND) -> HWND {
            if !self.parent.is_null() {
                window = self.parent;
                self.parent = std::ptr::null_mut();
            }
            loop {
                window = self.step(window);
                if window.is_null() || valid(window, self.mode) {
                    break;
                }
            }
            self.uwp(window)
        }

        fn uwp(&mut self, window: HWND) -> HWND {
            if !window.is_null() && is_uwp(window) {
                let child = uwp_actual(window);
                if !child.is_null() {
                    self.parent = window;
                    return child;
                }
            }
            window
        }

        /// `first_window`
        pub(crate) fn first(&mut self) -> HWND {
            // SAFETY : énumération de fenêtres du bureau.
            let mut window =
                unsafe { FindWindowExW(GetDesktopWindow(), std::ptr::null_mut(), std::ptr::null(), std::ptr::null()) };
            if window.is_null() {
                self.use_findwindowex = false;
                // SAFETY : idem.
                window = unsafe { GetWindow(GetDesktopWindow(), GW_CHILD) };
            } else {
                self.use_findwindowex = true;
            }
            self.parent = std::ptr::null_mut();
            if !valid(window, self.mode) {
                window = self.next(window);
                if window.is_null() && self.use_findwindowex {
                    self.use_findwindowex = false;
                    // SAFETY : idem.
                    window = unsafe { GetWindow(GetDesktopWindow(), GW_CHILD) };
                    if !valid(window, self.mode) {
                        window = self.next(window);
                    }
                }
                return window;
            }
            self.uwp(window)
        }
    }

    /// `ms_fill_window_list` : fenêtres dans l'ordre d'OBS, avec ses règles
    /// (`add_window`) ; `keep` filtre comme `add_window_cb`.
    pub fn windows(mode: SearchMode, keep: impl Fn(&WindowInfo) -> bool) -> Vec<WindowInfo> {
        let mut out = Vec::new();
        let mut walk = Walk { mode, parent: std::ptr::null_mut(), use_findwindowex: false };
        let mut window = walk.first();
        // Garde-fou : une liste de fenêtres qui bouclerait.
        let mut guard = 0;
        while !window.is_null() && guard < 10_000 {
            guard += 1;
            if let Some(exe) = window_exe(window)
                && !is_internal_exe(&exe)
            {
                let title = window_title(window);
                if !(exe == "explorer.exe" && title.is_empty()) {
                    let info = WindowInfo { title, class: window_class(window), exe };
                    if keep(&info) {
                        out.push(info);
                    }
                }
            }
            window = walk.next(window);
        }
        out
    }

    /// `GetMonitorTarget` puis `GetMonitorName`.
    fn monitor_name(device: &[u16]) -> Option<String> {
        let (mut paths_n, mut modes_n) = (0u32, 0u32);
        // SAFETY : tailles reçues dans des u32 locaux.
        if unsafe { GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths_n, &mut modes_n) } != 0
            || paths_n == 0
            || modes_n == 0
        {
            return None;
        }
        // SAFETY : structures C sans invariant, remplies par Windows.
        let mut paths: Vec<DISPLAYCONFIG_PATH_INFO> = vec![unsafe { std::mem::zeroed() }; paths_n as usize];
        let mut modes: Vec<DISPLAYCONFIG_MODE_INFO> = vec![unsafe { std::mem::zeroed() }; modes_n as usize];
        // SAFETY : tableaux de la taille annoncée.
        let r = unsafe {
            QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut paths_n,
                paths.as_mut_ptr(),
                &mut modes_n,
                modes.as_mut_ptr(),
                std::ptr::null_mut(),
            )
        };
        if r != 0 {
            return None;
        }
        let device = wide(device);
        for path in &paths[..paths_n as usize] {
            // SAFETY : en-tête rempli comme en C, taille de la structure passée.
            unsafe {
                let mut source: DISPLAYCONFIG_SOURCE_DEVICE_NAME = std::mem::zeroed();
                source.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
                source.header.size = size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
                source.header.adapterId = path.sourceInfo.adapterId;
                source.header.id = path.sourceInfo.id;
                if DisplayConfigGetDeviceInfo(&mut source.header) == 0 && wide(&source.viewGdiDeviceName) == device {
                    let mut target: DISPLAYCONFIG_TARGET_DEVICE_NAME = std::mem::zeroed();
                    target.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
                    target.header.size = size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
                    target.header.adapterId = path.sourceInfo.adapterId;
                    target.header.id = path.targetInfo.id;
                    if DisplayConfigGetDeviceInfo(&mut target.header) == 0 {
                        return Some(wide(&target.monitorFriendlyDeviceName));
                    }
                    return None;
                }
            }
        }
        None
    }

    unsafe extern "system" fn collect(handle: HMONITOR, _: HDC, _: *mut RECT, param: LPARAM) -> BOOL {
        // SAFETY : `param` est le `Vec` passé par `monitors` ci-dessous.
        let list = unsafe { &mut *(param as *mut Vec<HMONITOR>) };
        list.push(handle);
        1
    }

    /// Écrans dans l'ordre d'`EnumDisplayMonitors`.
    pub fn monitors() -> Vec<MonitorInfo> {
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
        let mut out = Vec::new();
        for h in handles {
            // SAFETY : structure dimensionnée par `cbSize`, comme en C.
            unsafe {
                let mut mi: MONITORINFOEXW = std::mem::zeroed();
                mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
                if GetMonitorInfoW(h, &mut mi as *mut MONITORINFOEXW as *mut MONITORINFO) == 0 {
                    continue;
                }
                let r = mi.monitorInfo.rcMonitor;
                let name = monitor_name(&mi.szDevice).unwrap_or_else(|| "[OBS: Unknown]".to_owned());
                let mut dev: DISPLAY_DEVICEW = std::mem::zeroed();
                dev.cb = size_of::<DISPLAY_DEVICEW>() as u32;
                let id = if EnumDisplayDevicesW(mi.szDevice.as_ptr(), 0, &mut dev, EDD_GET_DEVICE_INTERFACE_NAME) != 0 {
                    wide(&dev.DeviceID)
                } else {
                    wide(&mi.szDevice)
                };
                out.push(MonitorInfo {
                    id,
                    device: wide(&mi.szDevice),
                    name,
                    x: r.left,
                    y: r.top,
                    width: r.right - r.left,
                    height: r.bottom - r.top,
                    primary: mi.monitorInfo.dwFlags == MONITORINFOF_PRIMARY,
                });
            }
        }
        out
    }
}

/// Numéro de build de Windows (`get_win_ver`) : WGC à partir de 18362
/// (1903), curseur WGC et audio d'application à partir de 19041 (2004).
#[cfg(windows)]
pub fn windows_build() -> u32 {
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    let key: Vec<u16> = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion".encode_utf16().chain([0]).collect();
    let name: Vec<u16> = "CurrentBuildNumber".encode_utf16().chain([0]).collect();
    let mut buf = [0u16; 32];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY : chaînes terminées par zéro, tampon et taille en octets passés.
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if r != 0 {
        return 0;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().parse().unwrap_or(0)
}

/// Fenêtres capturables, dans l'ordre et avec les règles d'OBS.
#[cfg(windows)]
pub fn windows(mode: SearchMode, keep: impl Fn(&WindowInfo) -> bool) -> Vec<WindowInfo> {
    imp::windows(mode, keep)
}

/// Écrans branchés.
#[cfg(windows)]
pub fn monitors() -> Vec<MonitorInfo> {
    imp::monitors()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chaine_de_fenetre_d_obs() {
        let w = WindowInfo { title: "Jeu: #1".into(), class: "SDL_app".into(), exe: "jeu.exe".into() };
        assert_eq!(w.encoded(), "Jeu#3A #221:SDL_app:jeu.exe");
        assert_eq!(WindowInfo::decode(&w.encoded()), Some(w.clone()));
        assert_eq!(w.description(), "[jeu.exe]: Jeu: #1");
        assert_eq!(WindowInfo::decode("a:b"), None);
        assert_eq!(WindowInfo::decode("::").unwrap(), WindowInfo::default());
        assert!(is_internal_exe("GameBar.exe") && is_internal_exe("WindowsInternal.Shell.exe"));
        assert!(!is_internal_exe("obs64.exe"));
    }

    #[test]
    fn description_d_un_ecran() {
        let m = MonitorInfo {
            id: "x".into(),
            device: r"\\.\DISPLAY1".into(),
            name: "DELL".into(),
            x: -1920,
            y: 0,
            width: 1920,
            height: 1080,
            primary: true,
        };
        assert_eq!(m.description("Écran principal"), "DELL: 1920x1080 @ -1920,0 (Écran principal)");
    }

    #[cfg(windows)]
    #[test]
    fn enumeration_sans_planter() {
        let _ = windows(SearchMode::IncludeMinimized, |_| true);
        assert!(!monitors().is_empty());
        assert!(windows_build() > 10_000);
    }
}
