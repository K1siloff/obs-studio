//! Couche système (`obs-windows.c`) : lecture du clavier pour le fil des
//! raccourcis, et noms des touches tels que Windows les affiche.
//!
//! Seul Windows est pris en charge pour l'instant ; ailleurs, [`is_pressed`]
//! n'existe pas.

pub mod appaudio;
pub mod capture;
pub mod cef;
pub mod crash;
pub mod dshow;
pub mod dshow_control;
pub mod dshow_vendor;
pub mod dshowcap;
pub mod encode;
pub mod ffmpeg;
pub mod gamecap;
pub mod gpus;
pub mod lua;
pub mod python;
pub mod remux;
pub mod resample;
pub mod screen;
pub mod speech;
pub mod system;
pub mod text;
pub mod tts;
pub mod vcam;
pub mod vst;
pub mod wgc;
pub mod whip;
pub mod wincap;
pub mod yuv;

use obs_hotkey::{Hotkeys, Key, KeyCombination, modifiers};

#[cfg(windows)]
mod win {
    #[link(name = "user32")]
    unsafe extern "system" {
        pub fn GetAsyncKeyState(vk: i32) -> i16;
        pub fn MapVirtualKeyW(code: u32, map_type: u32) -> u32;
        pub fn GetKeyNameTextW(lparam: i32, buf: *mut u16, size: i32) -> i32;
    }
}

#[cfg(windows)]
fn vk_down(vk: i32) -> bool {
    // SAFETY : fonction sans pointeur, toute valeur de `vk` est acceptée.
    let state = unsafe { win::GetAsyncKeyState(vk) };
    (state as u16 & 0x8000) != 0
}

/// `obs_hotkeys_platform_is_pressed` : la touche est enfoncée en ce moment.
#[cfg(windows)]
pub fn is_pressed(key: Key) -> bool {
    if key == Key::META {
        return vk_down(0x5B) || vk_down(0x5C);
    }
    vk_down(key.to_virtual_key())
}

/// `obs_key_to_str` : nom affiché d'une touche (celui de la disposition du
/// clavier Windows quand il existe, sinon son nom d'OBS).
#[cfg(windows)]
pub fn key_to_string(hotkeys: &Hotkeys, key: Key) -> String {
    if key == Key::NONE {
        return String::new();
    }
    if key >= Key::F13 && key <= Key::F24 {
        return format!("F{}", key.0 - Key::F13.0 + 13);
    }
    if key >= Key::MOUSE1 && key <= Key::MOUSE29 {
        return hotkeys
            .key_translation(key, "")
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| format!("Mouse {}", key.0 - Key::MOUSE1.0 + 1));
    }
    if key == Key::PAUSE {
        return hotkeys.key_translation(key, "Pause").unwrap_or_default();
    }
    if key == Key::META {
        return hotkeys.key_translation(key, "Windows").unwrap_or_default();
    }

    let vk = key.to_virtual_key();
    // SAFETY : fonction sans pointeur.
    let mut scan = (unsafe { win::MapVirtualKeyW(vk as u32, 0) } << 16) as i32;
    // VK_HOME, END, LEFT, UP, RIGHT, DOWN, PRIOR, NEXT, INSERT, DELETE, NUMLOCK
    if matches!(vk, 0x24 | 0x23 | 0x25 | 0x26 | 0x27 | 0x28 | 0x21 | 0x22 | 0x2D | 0x2E | 0x90) {
        scan |= 0x0100_0000;
    }
    if (key < Key::VK_CANCEL || key > Key::VK_OEM_CLEAR) && scan != 0 {
        let mut buf = [0u16; 128];
        // SAFETY : `buf` est valide pour 128 caractères, la taille passée.
        let n = unsafe { win::GetKeyNameTextW(scan, buf.as_mut_ptr(), buf.len() as i32) };
        if n > 0 {
            return String::from_utf16_lossy(&buf[..n as usize]);
        }
    }
    key.name().to_owned()
}

/// `obs_key_combination_to_str` : « Ctrl + Windows + Alt + Maj + touche ».
#[cfg(windows)]
pub fn combination_to_string(hotkeys: &Hotkeys, combo: KeyCombination) -> String {
    let mut parts = Vec::new();
    for (flag, key) in [
        (modifiers::CONTROL, Key::CONTROL),
        (modifiers::COMMAND, Key::META),
        (modifiers::ALT, Key::ALT),
        (modifiers::SHIFT, Key::SHIFT),
    ] {
        if combo.modifiers & flag != 0 {
            parts.push(key_to_string(hotkeys, key));
        }
    }
    if combo.key != Key::NONE {
        parts.push(key_to_string(hotkeys, combo.key));
    }
    parts.retain(|p| !p.is_empty());
    parts.join(" + ")
}

/// Fenêtre principale : afficher (restaurée si réduite, mise au premier
/// plan) ou cacher, pour la zone de notification.
#[cfg(windows)]
pub fn show_window(hwnd: isize, show: bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IsIconic, SW_HIDE, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow,
    };
    let h = hwnd as windows_sys::Win32::Foundation::HWND;
    // SAFETY : poignée d'une fenêtre de ce processus ; une poignée devenue
    // invalide fait seulement échouer les appels.
    unsafe {
        if show {
            ShowWindow(h, if IsIconic(h) != 0 { SW_RESTORE } else { SW_SHOW });
            SetForegroundWindow(h);
        } else {
            ShowWindow(h, SW_HIDE);
        }
    }
}

/// Changement d'état de la fenêtre principale (`changeEvent` de Qt).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowChange {
    Minimized,
    Restored,
    Shown(bool),
}

#[cfg(windows)]
static WINDOW_WATCH: std::sync::OnceLock<fn(isize, WindowChange)> = std::sync::OnceLock::new();

#[cfg(windows)]
unsafe extern "system" fn watch_proc(
    hwnd: windows_sys::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows_sys::Win32::Foundation::WPARAM,
    lparam: windows_sys::Win32::Foundation::LPARAM,
    _id: usize,
    _data: usize,
) -> windows_sys::Win32::Foundation::LRESULT {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SIZE_MAXIMIZED, SIZE_MINIMIZED, SIZE_RESTORED, WM_SHOWWINDOW, WM_SIZE,
    };
    // SAFETY : message transmis tel quel à la procédure suivante.
    let r = unsafe { windows_sys::Win32::UI::Shell::DefSubclassProc(hwnd, msg, wparam, lparam) };
    if let Some(f) = WINDOW_WATCH.get() {
        match msg {
            WM_SIZE if wparam as u32 == SIZE_MINIMIZED => f(hwnd as isize, WindowChange::Minimized),
            WM_SIZE if wparam as u32 == SIZE_RESTORED || wparam as u32 == SIZE_MAXIMIZED => {
                f(hwnd as isize, WindowChange::Restored)
            }
            WM_SHOWWINDOW => f(hwnd as isize, WindowChange::Shown(wparam != 0)),
            _ => {}
        }
    }
    r
}

/// Suit les réductions et affichages de la fenêtre principale (une seule
/// fois) ; `f` est appelé sur le fil de la fenêtre.
#[cfg(windows)]
pub fn watch_window(hwnd: isize, f: fn(isize, WindowChange)) -> bool {
    if WINDOW_WATCH.set(f).is_err() {
        return false;
    }
    // SAFETY : fenêtre de ce fil ; `watch_proc` vit autant que le programme.
    unsafe { windows_sys::Win32::UI::Shell::SetWindowSubclass(hwnd as _, Some(watch_proc), 1, 0) != 0 }
}

/// Fenêtres principales des processus `pids` : sans propriétaire (même
/// cachées dans la zone de notification) et dont le titre commence par
/// `prefix`. Les fenêtres flottantes (docks, projecteurs) ont un
/// propriétaire et ne sont pas retenues.
#[cfg(windows)]
pub fn find_main_windows(pids: &[u32], prefix: &str) -> Vec<isize> {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GW_OWNER, GetWindow, GetWindowTextW, GetWindowThreadProcessId,
    };
    use windows_sys::core::BOOL;

    struct State<'a> {
        pids: &'a [u32],
        prefix: &'a str,
        found: Vec<isize>,
    }
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY : `lparam` est le `State` passé à `EnumWindows`, vivant
        // pendant tout l'appel.
        let st = unsafe { &mut *(lparam as *mut State) };
        let mut id = 0u32;
        // SAFETY : `hwnd` vient de l'énumération.
        unsafe { GetWindowThreadProcessId(hwnd, &mut id) };
        // SAFETY : lecture d'état d'une fenêtre énumérée.
        if !st.pids.contains(&id) || !unsafe { GetWindow(hwnd, GW_OWNER) }.is_null() {
            return 1;
        }
        let mut buf = [0u16; 256];
        // SAFETY : tampon de 256 caractères, taille donnée.
        let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) }.max(0) as usize;
        if String::from_utf16_lossy(&buf[..n]).starts_with(st.prefix) {
            st.found.push(hwnd as isize);
        }
        1
    }
    let mut st = State { pids, prefix, found: Vec::new() };
    // SAFETY : rappel valide, `st` vit jusqu'au retour d'`EnumWindows`.
    unsafe { EnumWindows(Some(each), &mut st as *mut State as LPARAM) };
    st.found
}

/// Demande la fermeture (WM_CLOSE, comme la croix) de ces fenêtres.
/// Renvoie le nombre de fenêtres prévenues.
#[cfg(windows)]
pub fn close_windows(windows: &[isize]) -> usize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
    // SAFETY : message sans pointeur ; une fenêtre disparue fait échouer
    // l'envoi sans effet.
    windows.iter().filter(|h| unsafe { PostMessageW(**h as _, WM_CLOSE, 0, 0) } != 0).count()
}

/// Fenêtre visible (pas cachée dans la zone de notification).
#[cfg(windows)]
pub fn window_visible(hwnd: isize) -> bool {
    // SAFETY : lecture d'état, poignée invalide = faux.
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd as _) != 0 }
}

/// `QSystemTrayIcon::showMessage` : bulle de dix secondes sur l'icône de
/// la zone de notification portée par la fenêtre cachée `hwnd`. Son
/// identifiant n'est pas public : la seule icône de cette fenêtre accepte
/// `NIM_MODIFY`, les autres numéros échouent sans effet.
#[cfg(windows)]
pub fn tray_balloon(hwnd: isize, title: &str, body: &str, warning: bool) -> bool {
    use windows_sys::Win32::UI::Shell::{
        NIF_INFO, NIIF_INFO, NIIF_WARNING, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW,
    };
    fn fill(dst: &mut [u16], s: &str) {
        let n = dst.len() - 1;
        for (d, c) in dst.iter_mut().zip(s.encode_utf16().take(n).chain(std::iter::repeat(0))) {
            *d = c;
        }
    }
    let mut nid = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd as _,
        uFlags: NIF_INFO,
        dwInfoFlags: if warning { NIIF_WARNING } else { NIIF_INFO },
        ..Default::default()
    };
    nid.Anonymous.uTimeout = 10_000;
    fill(&mut nid.szInfoTitle, title);
    fill(&mut nid.szInfo, body);
    for id in 1..=64 {
        nid.uID = id;
        // SAFETY : structure complète et taille juste ; une poignée ou un
        // numéro inconnus font seulement échouer l'appel.
        if unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) } != 0 {
            return true;
        }
    }
    false
}

/// Fenêtre réduite dans la barre des tâches.
#[cfg(windows)]
pub fn window_minimized(hwnd: isize) -> bool {
    // SAFETY : lecture d'état, poignée invalide = faux.
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsIconic(hwnd as _) != 0 }
}

/// `SetDisplayAffinity` d'OBS : masque (ou montre de nouveau) toutes les
/// fenêtres de premier niveau de ce processus aux captures d'écran
/// (`WDA_EXCLUDEFROMCAPTURE`, Windows 10 2004 et plus). Renvoie le nombre
/// de fenêtres réglées.
#[cfg(windows)]
pub fn hide_own_windows_from_capture(hide: bool) -> usize {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
    };
    use windows_sys::core::BOOL;

    struct State {
        pid: u32,
        affinity: u32,
        count: usize,
    }
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY : `lparam` est le `State` passé à `EnumWindows` ci-dessous,
        // vivant pendant tout l'appel.
        let st = unsafe { &mut *(lparam as *mut State) };
        let mut id = 0u32;
        // SAFETY : `hwnd` vient de l'énumération ; `id` est un u32 valide.
        unsafe { GetWindowThreadProcessId(hwnd, &mut id) };
        // SAFETY : fenêtre de ce processus, valeur d'affinité documentée.
        if id == st.pid && unsafe { SetWindowDisplayAffinity(hwnd, st.affinity) } != 0 {
            st.count += 1;
        }
        1
    }
    // SAFETY : sans argument.
    let pid = unsafe { GetCurrentProcessId() };
    let mut st = State { pid, affinity: if hide { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE }, count: 0 };
    // SAFETY : rappel valide, `st` vit jusqu'au retour d'`EnumWindows`.
    unsafe { EnumWindows(Some(each), &mut st as *mut State as LPARAM) };
    st.count
}

/// Lance le fil des raccourcis (toutes les 25 ms) sur le clavier réel.
#[cfg(windows)]
pub fn spawn_hotkey_thread(hotkeys: std::sync::Arc<Hotkeys>) -> obs_hotkey::HotkeyThread {
    obs_hotkey::HotkeyThread::spawn(hotkeys, is_pressed)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn noms_et_clavier() {
        let hk = Hotkeys::default();
        assert_eq!(key_to_string(&hk, Key::F15), "F15");
        assert_eq!(key_to_string(&hk, Key::MOUSE3), "Mouse 3");
        assert_eq!(key_to_string(&hk, Key::META), "Windows");
        assert!(!key_to_string(&hk, Key::A).is_empty());
        assert_eq!(combination_to_string(&hk, KeyCombination::new(0, Key::F13)), "F13");
        let s = combination_to_string(&hk, KeyCombination::new(modifiers::CONTROL | modifiers::SHIFT, Key::F14));
        assert!(s.ends_with(" + F14") && s.matches(" + ").count() == 2, "{s}");
        // Lecture réelle : ne doit pas planter (l'état dépend du clavier).
        let _ = is_pressed(Key::A);
        let _ = is_pressed(Key::META);
    }
}

/// Fenêtre de ce programme donnée par son HWND, pour y poser une fenêtre
/// enfant (page d'un dock Internet).
#[cfg(windows)]
pub struct HwndParent(pub isize);

#[cfg(windows)]
impl raw_window_handle::HasWindowHandle for HwndParent {
    fn window_handle(&self) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        use raw_window_handle::{HandleError, RawWindowHandle, Win32WindowHandle, WindowHandle};
        let h = std::num::NonZeroIsize::new(self.0).ok_or(HandleError::Unavailable)?;
        // SAFETY : le HWND est celui d'une fenêtre de ce programme, ouverte
        // pendant l'emprunt (vérifié par l'appelant à chaque image).
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(Win32WindowHandle::new(h))) })
    }
}
