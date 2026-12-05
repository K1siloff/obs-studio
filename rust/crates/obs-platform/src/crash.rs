//! Plantages natifs (`obs-windows.c`, `main_crash_handler`) : une exception
//! que rien n'a traitée (accès mémoire invalide dans une bibliothèque C…)
//! est confiée à l'application avant la fin du programme, pour qu'elle
//! écrive son rapport. Les paniques Rust passent, elles, par
//! `std::panic::set_hook`.

/// Exception non traitée : code (`0xC0000005`…), adresse fautive et module
/// qui la contient (`obs-rs-studio.exe+0x1234`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeCrash {
    pub code: u32,
    pub address: usize,
    pub module: Option<(String, usize)>,
}

/// Nom d'usage d'un code d'exception Windows.
pub fn exception_name(code: u32) -> &'static str {
    match code {
        0xC000_0005 => "EXCEPTION_ACCESS_VIOLATION",
        0xC000_001D => "EXCEPTION_ILLEGAL_INSTRUCTION",
        0xC000_0094 => "EXCEPTION_INT_DIVIDE_BY_ZERO",
        0xC000_00FD => "EXCEPTION_STACK_OVERFLOW",
        0xC000_0409 => "STATUS_STACK_BUFFER_OVERRUN",
        0xC000_0374 => "STATUS_HEAP_CORRUPTION",
        0x8000_0003 => "EXCEPTION_BREAKPOINT",
        0xC000_0006 => "EXCEPTION_IN_PAGE_ERROR",
        0xC000_008C => "EXCEPTION_ARRAY_BOUNDS_EXCEEDED",
        _ => "",
    }
}

#[cfg(windows)]
mod imp {
    use super::NativeCrash;
    use std::ffi::c_void;
    use std::sync::OnceLock;

    #[repr(C)]
    struct ExceptionRecord {
        code: u32,
        flags: u32,
        record: *mut ExceptionRecord,
        address: *mut c_void,
        params: u32,
        info: [usize; 15],
    }

    #[repr(C)]
    struct ExceptionPointers {
        record: *mut ExceptionRecord,
        context: *mut c_void,
    }

    type Filter = unsafe extern "system" fn(*const ExceptionPointers) -> i32;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetUnhandledExceptionFilter(f: Option<Filter>) -> Option<Filter>;
        fn GetModuleHandleExW(flags: u32, name: *const c_void, module: *mut *mut c_void) -> i32;
        fn GetModuleFileNameW(module: *mut c_void, buf: *mut u16, size: u32) -> u32;
    }

    const FROM_ADDRESS: u32 = 0x4;
    const UNCHANGED_REFCOUNT: u32 = 0x2;
    const EXECUTE_HANDLER: i32 = 1;

    static HANDLER: OnceLock<fn(&NativeCrash)> = OnceLock::new();

    /// Module chargé qui contient `address`, et son décalage.
    pub fn module_of(address: usize) -> Option<(String, usize)> {
        let mut module = std::ptr::null_mut();
        // SAFETY : `address` n'est qu'une valeur cherchée parmi les modules
        // (FROM_ADDRESS), le compteur du module n'est pas touché.
        let ok =
            unsafe { GetModuleHandleExW(FROM_ADDRESS | UNCHANGED_REFCOUNT, address as *const c_void, &mut module) };
        if ok == 0 || module.is_null() {
            return None;
        }
        let mut buf = [0u16; 520];
        // SAFETY : tampon de 520 caractères, sa taille est donnée.
        let n = unsafe { GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) } as usize;
        let path = String::from_utf16_lossy(&buf[..n.min(buf.len())]);
        let name = path.rsplit(['\\', '/']).next().unwrap_or(&path).to_owned();
        Some((name, address.wrapping_sub(module as usize)))
    }

    unsafe extern "system" fn filter(info: *const ExceptionPointers) -> i32 {
        // SAFETY : Windows passe un pointeur valide le temps de l'appel.
        let record = unsafe { info.as_ref().and_then(|i| i.record.as_ref()) };
        if let (Some(r), Some(h)) = (record, HANDLER.get()) {
            let address = r.address as usize;
            h(&NativeCrash { code: r.code, address, module: module_of(address) });
        }
        EXECUTE_HANDLER
    }

    pub fn install(handler: fn(&NativeCrash)) {
        if HANDLER.set(handler).is_ok() {
            // SAFETY : `filter` vit autant que le programme.
            unsafe { SetUnhandledExceptionFilter(Some(filter)) };
        }
    }
}

/// Installe `handler` pour les exceptions natives non traitées (une seule
/// fois). Le programme se termine ensuite, comme dans OBS.
#[cfg(windows)]
pub fn on_native_crash(handler: fn(&NativeCrash)) {
    imp::install(handler);
}

#[cfg(not(windows))]
pub fn on_native_crash(_handler: fn(&NativeCrash)) {}

/// Module qui contient une adresse (Windows seulement).
pub fn module_of(address: usize) -> Option<(String, usize)> {
    #[cfg(windows)]
    {
        imp::module_of(address)
    }
    #[cfg(not(windows))]
    {
        let _ = address;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noms_des_exceptions() {
        assert_eq!(exception_name(0xC000_0005), "EXCEPTION_ACCESS_VIOLATION");
        assert_eq!(exception_name(1), "");
    }

    #[cfg(windows)]
    #[test]
    fn module_d_une_adresse_du_programme() {
        let f = noms_des_exceptions as *const () as usize;
        let (name, offset) = module_of(f).unwrap();
        assert!(name.to_ascii_lowercase().ends_with(".exe"), "{name}");
        assert!(offset > 0 && offset < f);
        assert_eq!(module_of(0), None);
    }
}
