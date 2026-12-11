//! Réglages système de la page Avancé d'OBS (`platform-windows.cpp`,
//! `net-if.c`) : priorité du processus, atténuation audio de Windows et
//! adresses réseau proposées pour « Lier à ».

/// Met un fichier à la corbeille de Windows (jamais effacé pour de bon).
pub fn move_to_trash(path: &std::path::Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::Shell::{
            FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING,
            SHFILEOPSTRUCTW, SHFileOperationW,
        };
        // Liste de chemins terminée par deux zéros.
        let from: Vec<u16> = path.as_os_str().encode_wide().chain([0, 0]).collect();
        // SAFETY : structure remise à zéro puis remplie ; `from` vit pendant
        // l'appel.
        let (code, aborted) = unsafe {
            let mut op: SHFILEOPSTRUCTW = std::mem::zeroed();
            op.wFunc = FO_DELETE;
            op.pFrom = from.as_ptr();
            op.fFlags = (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT | FOF_WANTNUKEWARNING) as u16;
            (SHFileOperationW(&mut op), op.fAnyOperationsAborted != 0)
        };
        if code != 0 || aborted {
            return Err(format!("La corbeille a refusé ce fichier (code {code})."));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err("La corbeille n'est pas gérée sur ce système.".into())
    }
}

/// `SetProcessPriority` : `High`, `AboveNormal`, `Normal`, `BelowNormal`
/// ou `Idle` ; faux pour une autre valeur ou un refus du système.
pub fn set_process_priority(priority: &str) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{
            ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess, HIGH_PRIORITY_CLASS,
            IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, SetPriorityClass,
        };
        let class = match priority {
            "High" => HIGH_PRIORITY_CLASS,
            "AboveNormal" => ABOVE_NORMAL_PRIORITY_CLASS,
            "Normal" => NORMAL_PRIORITY_CLASS,
            "BelowNormal" => BELOW_NORMAL_PRIORITY_CLASS,
            "Idle" => IDLE_PRIORITY_CLASS,
            _ => return false,
        };
        // SAFETY : pseudo-handle du processus courant, classe valide.
        unsafe { SetPriorityClass(GetCurrentProcess(), class) != 0 }
    }
    #[cfg(not(windows))]
    {
        let _ = priority;
        false
    }
}

/// `DisableAudioDucking` : la session audio du processus (sortie par
/// défaut) refuse (`true`) ou accepte l'atténuation automatique de Windows
/// pendant les communications. Faux si Windows refuse.
pub fn disable_audio_ducking(disable: bool) -> bool {
    #[cfg(windows)]
    {
        // Fil à part : son propre appartement COM, quel que soit celui de
        // la fenêtre.
        std::thread::spawn(move || ducking(disable)).join().unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        let _ = disable;
        false
    }
}

#[cfg(windows)]
fn ducking(disable: bool) -> bool {
    use windows::Win32::Media::Audio::{
        IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender,
    };
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    };
    use windows::core::Interface;
    // SAFETY : COM initialisé sur ce fil puis libéré ; interfaces tenues
    // par des pointeurs comptés.
    unsafe {
        let init = CoInitializeEx(None, COINIT_MULTITHREADED);
        let r = (|| -> windows::core::Result<()> {
            let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let dev = en.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let mgr: IAudioSessionManager2 = dev.Activate(CLSCTX_ALL, None)?;
            let ctl = mgr.GetAudioSessionControl(None, 0)?;
            let ctl2: IAudioSessionControl2 = ctl.cast()?;
            ctl2.SetDuckingPreference(disable)
        })();
        if init.is_ok() {
            CoUninitialize();
        }
        r.is_ok()
    }
}

/// L'application est au premier plan (`QGuiApplication::applicationState`) :
/// la fenêtre active appartient à ce processus.
pub fn app_in_focus() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
        // SAFETY : fenêtre éventuellement nulle, identifiant écrit en sortie.
        unsafe {
            let w = GetForegroundWindow();
            if w.is_null() {
                return false;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(w, &mut pid);
            pid == std::process::id()
        }
    }
    #[cfg(not(windows))]
    {
        true
    }
}

#[cfg(windows)]
fn window_title(w: windows_sys::Win32::Foundation::HWND) -> Option<String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowTextLengthW, GetWindowTextW};
    // SAFETY : longueur puis tampon de `len + 1` caractères.
    unsafe {
        let len = GetWindowTextLengthW(w).max(0) as usize;
        let mut buf = vec![0u16; len + 1];
        let n = GetWindowTextW(w, buf.as_mut_ptr(), buf.len() as i32);
        // Titre vide : `GetWindowTextW` renvoie 0, fenêtre ignorée.
        if n <= 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..n as usize]))
    }
}

/// `GetCurrentWindowTitle` du sélecteur de scène automatique : titre de la
/// fenêtre active, vide si elle appartient à ce programme.
pub fn foreground_title() -> String {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
        // SAFETY : fenêtre éventuellement nulle, identifiant écrit en sortie.
        unsafe {
            let w = GetForegroundWindow();
            let mut pid = 0u32;
            GetWindowThreadProcessId(w, &mut pid);
            if w.is_null() || pid == std::process::id() {
                return String::new();
            }
            window_title(w).unwrap_or_default()
        }
    }
    #[cfg(not(windows))]
    {
        String::new()
    }
}

/// `GetWindowList` : titres des fenêtres de premier niveau visibles des
/// autres programmes (ni fenêtres d'outils ni fenêtres enfants), dans
/// l'ordre d'empilement.
pub fn top_window_titles() -> Vec<String> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GW_CHILD, GW_HWNDNEXT, GWL_EXSTYLE, GWL_STYLE, GetDesktopWindow, GetWindow, GetWindowLongPtrW,
            GetWindowThreadProcessId, IsWindowVisible, WS_CHILD, WS_EX_TOOLWINDOW,
        };
        let mut out = Vec::new();
        // SAFETY : parcours des fenêtres du bureau ; chaque HWND vient de
        // `GetWindow`.
        unsafe {
            let mut w = GetWindow(GetDesktopWindow(), GW_CHILD);
            while !w.is_null() {
                let mut pid = 0u32;
                GetWindowThreadProcessId(w, &mut pid);
                let style = GetWindowLongPtrW(w, GWL_STYLE) as u32;
                let ex = GetWindowLongPtrW(w, GWL_EXSTYLE) as u32;
                if IsWindowVisible(w) != 0
                    && pid != std::process::id()
                    && ex & WS_EX_TOOLWINDOW == 0
                    && style & WS_CHILD == 0
                    && let Some(t) = window_title(w)
                {
                    out.push(t);
                }
                w = GetWindow(w, GW_HWNDNEXT);
            }
        }
        out
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Fenêtres visibles de premier niveau de ce programme.
pub fn own_windows() -> Vec<isize> {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible};
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> windows_sys::core::BOOL {
        // SAFETY : `lparam` est la liste passée à `EnumWindows`, vivante
        // pendant tout l'appel.
        let list = unsafe { &mut *(lparam as *mut Vec<isize>) };
        let mut pid = 0u32;
        // SAFETY : `hwnd` vient de l'énumération.
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        // SAFETY : lecture d'état d'une fenêtre énumérée.
        if pid == std::process::id() && unsafe { IsWindowVisible(hwnd) } != 0 {
            list.push(hwnd as isize);
        }
        1
    }
    let mut list: Vec<isize> = Vec::new();
    // SAFETY : rappel valide, `list` vit jusqu'au retour.
    unsafe { EnumWindows(Some(each), &mut list as *mut Vec<isize> as LPARAM) };
    list
}

/// Fenêtre de ce programme portant ce titre et sans propriétaire, confiée à
/// `owner` : elle reste au-dessus d'elle, et se réduit avec elle, comme une
/// `QDialog`. Windows la détruit aussi avec elle : `owner` doit lui survivre.
/// 0 si Windows ne l'a pas encore montrée.
pub fn adopt_window(title: &str, owner: isize) -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GW_OWNER, GWLP_HWNDPARENT, GetWindow, SetWindowLongPtrW};
    let list = own_windows();
    let found = list.iter().copied().find(|h| {
        // SAFETY : fenêtre énumérée à l'instant.
        let now = unsafe { GetWindow(*h as _, GW_OWNER) };
        *h != owner && now.is_null() && window_text(*h) == title
    });
    let Some(h) = found else { return 0 };
    if list.contains(&owner) {
        // SAFETY : deux fenêtres de ce programme ; `GWLP_HWNDPARENT` change
        // le propriétaire d'une fenêtre de premier niveau.
        unsafe { SetWindowLongPtrW(h as _, GWLP_HWNDPARENT, owner) };
    }
    h
}

/// Fenêtre posée au-dessus des autres, translucide (`alpha` de 0 à 255),
/// que les clics traversent (`through`) et qu'on peut cacher des captures
/// d'écran (`hidden`). Vrai si elle est bien au premier plan.
pub fn float_window(hwnd: isize, alpha: u8, through: bool, hidden: bool) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, HWND_NOTOPMOST, HWND_TOPMOST, LWA_ALPHA, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SetLayeredWindowAttributes, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos,
        WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
        WS_EX_TRANSPARENT,
    };
    let h = hwnd as _;
    // SAFETY : fenêtre de ce programme ; une fenêtre disparue est refusée.
    unsafe {
        let mut ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 | WS_EX_LAYERED | WS_EX_TOOLWINDOW;
        if through {
            ex |= WS_EX_TRANSPARENT | WS_EX_NOACTIVATE;
        } else {
            ex &= !(WS_EX_TRANSPARENT | WS_EX_NOACTIVATE);
        }
        SetWindowLongPtrW(h, GWL_EXSTYLE, ex as isize);
        SetLayeredWindowAttributes(h, 0, alpha, LWA_ALPHA);
        SetWindowDisplayAffinity(h, if hidden { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE });
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        let top = || GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0;
        SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, flags);
        if !top() {
            // Après une boîte modale d'un autre fil (pages de propriétés
            // d'un filtre), Windows répond « réussi » sans rien changer ;
            // un passage par le plan normal débloque le premier plan.
            SetWindowPos(h, HWND_NOTOPMOST, 0, 0, 0, 0, flags);
            SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, flags);
        }
        top()
    }
}

/// Titre d'une fenêtre.
pub fn window_text(hwnd: isize) -> String {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowTextW;
    let mut buf = [0u16; 512];
    // SAFETY : tampon de 512 caractères, taille donnée.
    let n = unsafe { GetWindowTextW(hwnd as _, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// La fenêtre reçoit la souris et le clavier ([`enable_window`]).
pub fn window_enabled(hwnd: isize) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
    // SAFETY : lecture d'état.
    unsafe { IsWindowEnabled(hwnd as _) != 0 }
}

/// `EnableWindow` : une fenêtre désactivée ne reçoit plus ni souris ni
/// clavier (boîte de dialogue ouverte). Vrai si son état a changé.
pub fn enable_window(hwnd: isize, on: bool) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, IsWindowEnabled};
    // SAFETY : une fenêtre disparue est simplement refusée.
    unsafe {
        if (IsWindowEnabled(hwnd as _) != 0) == on {
            return false;
        }
        EnableWindow(hwnd as _, i32::from(on));
    }
    true
}

/// Langues d'affichage préférées de l'utilisateur, dans l'ordre
/// (`GetUserPreferredUILanguages`, noms comme « fr-FR »).
pub fn preferred_ui_languages() -> Vec<String> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};
        let (mut num, mut len) = (0u32, 0u32);
        // SAFETY : premier appel pour la taille, puis tampon de `len` caractères.
        unsafe {
            if GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut num, std::ptr::null_mut(), &mut len) == 0 {
                return Vec::new();
            }
            let mut buf = vec![0u16; len as usize];
            if GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut num, buf.as_mut_ptr(), &mut len) == 0 {
                return Vec::new();
            }
            buf.split(|&c| c == 0).filter(|s| !s.is_empty()).take(num as usize).map(String::from_utf16_lossy).collect()
        }
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Nom du fuseau horaire (`_tzname` de la bibliothèque C, que `strftime`
/// rend pour `%Z`) : nom d'été pendant l'heure d'été, sinon nom d'hiver.
pub fn time_zone_name() -> String {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
        // SAFETY : structure remplie par Windows.
        let (tz, id) = unsafe {
            let mut tz: TIME_ZONE_INFORMATION = std::mem::zeroed();
            let id = GetTimeZoneInformation(&mut tz);
            if id == u32::MAX {
                return String::new();
            }
            (tz, id)
        };
        // TIME_ZONE_ID_DAYLIGHT
        let dst = id == 2;
        let name: &[u16] = if dst { &tz.DaylightName } else { &tz.StandardName };
        let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
        String::from_utf16_lossy(&name[..end])
    }
    #[cfg(not(windows))]
    {
        String::new()
    }
}

/// `netif_get_addrs` : adresses IPv4 et IPv6 des cartes actives (hors
/// boucle locale), en (nom affiché, adresse) : `[Carte] adresse`.
pub fn network_addresses() -> Vec<(String, String)> {
    #[cfg(windows)]
    {
        addresses()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

#[cfg(windows)]
fn addresses() -> Vec<(String, String)> {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses,
        IP_ADAPTER_ADDRESSES_LH,
    };
    const AF_UNSPEC: u32 = 0;
    const AF_INET: u16 = 2;
    const AF_INET6: u16 = 23;
    const ERROR_BUFFER_OVERFLOW: u32 = 111;
    const IF_OPER_STATUS_UP: i32 = 1;
    const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;

    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut len: u32 = 16384;
    let mut buf: Vec<u64> = Vec::new();
    let mut ok = false;
    for _ in 0..3 {
        buf = vec![0u64; (len as usize).div_ceil(8)];
        // SAFETY : tampon aligné de `len` octets au moins.
        let ret = unsafe {
            GetAdaptersAddresses(
                AF_UNSPEC,
                flags,
                std::ptr::null(),
                buf.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>(),
                &mut len,
            )
        };
        if ret != ERROR_BUFFER_OVERFLOW {
            ok = ret == 0;
            break;
        }
    }
    let mut out = Vec::new();
    if !ok {
        return out;
    }
    let mut cur = buf.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    while !cur.is_null() {
        // SAFETY : liste chaînée remplie par `GetAdaptersAddresses`, qui
        // vit dans `buf` jusqu'à la fin de la fonction.
        let a = unsafe { &*cur };
        cur = a.Next;
        if a.OperStatus != IF_OPER_STATUS_UP || a.IfType == IF_TYPE_SOFTWARE_LOOPBACK {
            continue;
        }
        let name = if a.FriendlyName.is_null() {
            String::new()
        } else {
            // SAFETY : chaîne large terminée par un zéro.
            let n = (0..).take_while(|&i| unsafe { *a.FriendlyName.add(i) } != 0).count();
            String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(a.FriendlyName, n) })
        };
        let mut u = a.FirstUnicastAddress;
        while !u.is_null() {
            // SAFETY : élément de la même liste.
            let ua = unsafe { &*u };
            u = ua.Next;
            let sa = ua.Address.lpSockaddr;
            if sa.is_null() {
                continue;
            }
            // SAFETY : `SOCKADDR` de la famille indiquée, de la taille de
            // `sockaddr_in` ou `sockaddr_in6`.
            let ip = unsafe {
                let bytes = sa.cast::<u8>();
                match (*sa).sa_family {
                    AF_INET => {
                        let b = std::slice::from_raw_parts(bytes.add(4), 4);
                        IpAddr::V4(Ipv4Addr::new(b[0], b[1], b[2], b[3]))
                    }
                    AF_INET6 => {
                        let mut b = [0u8; 16];
                        b.copy_from_slice(std::slice::from_raw_parts(bytes.add(8), 16));
                        IpAddr::V6(Ipv6Addr::from(b))
                    }
                    _ => continue,
                }
            };
            let ip = ip.to_string();
            let shown = if name.is_empty() { ip.clone() } else { format!("[{name}] {ip}") };
            out.push((shown, ip));
        }
    }
    out
}

/// Fenêtre de ce programme jamais montrée (0 si Windows la refuse), pour
/// porter des pages web qui travaillent hors de vue. À créer sur le fil de
/// l'interface, dont la boucle la sert.
#[cfg(windows)]
pub fn hidden_window(width: i32, height: i32) -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, WS_OVERLAPPEDWINDOW};
    let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
    // SAFETY : classe de Windows, chaînes terminées par un zéro.
    unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            [0u16].as_ptr(),
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            width,
            height,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        ) as isize
    }
}

/// Chiffre des données pour la session Windows de l'utilisateur (DPAPI,
/// `CryptProtectData`) : seul ce compte Windows peut les relire.
pub fn protect(data: &[u8]) -> Option<Vec<u8>> {
    dpapi(data, true)
}

/// Relit des données chiffrées par [`protect`].
pub fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
    dpapi(data, false)
}

fn dpapi(data: &[u8], encrypt: bool) -> Option<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };
    let input = CRYPT_INTEGER_BLOB { cbData: u32::try_from(data.len()).ok()?, pbData: data.as_ptr().cast_mut() };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    use std::ptr::null;
    // SAFETY : blocs valides pendant l'appel ; la sortie est allouée par
    // Windows et rendue par `LocalFree` plus bas.
    let ok = unsafe {
        if encrypt {
            CryptProtectData(&input, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        }
    };
    if ok == 0 || out.pbData.is_null() {
        return None;
    }
    // SAFETY : `out` vient de l'appel réussi ci-dessus.
    let v = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize) }.to_vec();
    // SAFETY : mémoire allouée par DPAPI.
    unsafe { LocalFree(out.pbData.cast()) };
    Some(v)
}

#[cfg(test)]
mod tests {

    #[test]
    fn chiffrement_dpapi() {
        let secret = b"jeton d'essai";
        let c = super::protect(secret).unwrap();
        assert_ne!(c.as_slice(), secret.as_slice());
        assert_eq!(super::unprotect(&c).unwrap(), secret);
        assert!(super::unprotect(b"pas chiffre").is_none());
    }

    use super::*;

    /// Fenêtre flottante : translucide, traversée par les clics, au-dessus,
    /// absente des captures ; puis de nouveau cliquable.
    #[test]
    fn fenetre_flottante() {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        // SAFETY : classe système, fenêtre cachée détruite à la fin.
        let h = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                50,
                50,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!h.is_null());
        // Affichée sans prendre la main, comme la fenêtre d'affichage en jeu.
        // SAFETY : fenêtre créée ci-dessus.
        unsafe { ShowWindow(h, SW_SHOWNOACTIVATE) };
        assert!(float_window(h as isize, 191, true, true), "{}", std::io::Error::last_os_error());
        let (mut key, mut alpha, mut flags, mut affinity) = (0, 0u8, 0, 0);
        // SAFETY : fenêtre créée ci-dessus.
        let ex = unsafe {
            GetLayeredWindowAttributes(h, &mut key, &mut alpha, &mut flags);
            GetWindowDisplayAffinity(h, &mut affinity);
            GetWindowLongPtrW(h, GWL_EXSTYLE) as u32
        };
        assert_eq!((alpha, flags & LWA_ALPHA), (191, LWA_ALPHA));
        for s in [WS_EX_LAYERED, WS_EX_TRANSPARENT, WS_EX_TOPMOST, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW] {
            assert_ne!(ex & s, 0, "{s:#x}");
        }
        assert_eq!(affinity, WDA_EXCLUDEFROMCAPTURE);
        float_window(h as isize, 255, false, false);
        // SAFETY : idem.
        let ex = unsafe {
            GetWindowDisplayAffinity(h, &mut affinity);
            GetWindowLongPtrW(h, GWL_EXSTYLE) as u32
        };
        assert_eq!((ex & WS_EX_TRANSPARENT, affinity), (0, WDA_NONE));
        // SAFETY : idem.
        unsafe { DestroyWindow(h) };
    }

    #[test]
    fn priorite_et_reseau() {
        assert!(!set_process_priority("Inconnue"));
        // Rien n'est affiché : seules la forme et la cohérence sont vérifiées.
        for (name, addr) in network_addresses() {
            assert!(addr.parse::<std::net::IpAddr>().is_ok());
            assert!(name.ends_with(&addr));
        }
    }

    /// Demande une sortie audio par défaut : lancé à la main
    /// (`cargo test -- --ignored`).
    #[test]
    #[ignore]
    fn attenuation_windows() {
        assert!(disable_audio_ducking(true));
        assert!(disable_audio_ducking(false));
    }
}
