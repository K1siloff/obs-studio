//! Couche système (`obs-windows.c`) : lecture du clavier pour le fil des
//! raccourcis, et noms des touches tels que Windows les affiche.
//!
//! Seul Windows est pris en charge pour l'instant ; ailleurs, [`is_pressed`]
//! n'existe pas.

pub mod capture;
pub mod crash;
pub mod dshow;
pub mod ffmpeg;
pub mod remux;
pub mod system;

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
