//! Python des scripts d'OBS (`obs-scripting-python-import.c` et le début
//! d'`obs_scripting_load_python`) : `python3XX.dll` chargée à l'exécution
//! depuis le dossier choisi dans « Paramètres Python », de 3.12 à 3.6
//! comme OBS, puis `Py_SetPythonHome`, `Py_Initialize`, `PySys_SetArgv`.
//!
//! Le reste passe par deux chaînes : Python appelle le module intégré
//! `_obsrs.call(texte)`, qui répond par le pont donné au chargement, et
//! l'application appelle `_obsrs.entry(texte)`, que le prélude écrit en
//! Python définit. Le verrou global (GIL) est pris pour chaque appel et
//! rendu ensuite, comme `lock_python` / `unlock_python`.

use std::sync::Mutex;

/// Réponse de l'application à un appel `_obsrs.call` venu de Python.
pub type Bridge = fn(&str) -> String;

/// Version chargée (`obs_scripting_python_version`) : majeure, mineure.
static LOADED: Mutex<Option<(u32, u32)>> = Mutex::new(None);

/// `obs_scripting_python_loaded`
pub fn loaded() -> bool {
    version().is_some()
}

/// Version chargée, `None` si Python ne l'est pas.
pub fn version() -> Option<(u32, u32)> {
    *LOADED.lock().unwrap_or_else(|e| e.into_inner())
}

/// `obs_scripting_load_python` : charge Python depuis `path` (dossier
/// d'installation, vide pour le dossier courant), installe `_obsrs`, lance
/// `prelude` (qui crée `obspython`) puis le script de démarrage d'OBS.
/// Vrai si Python est chargé, ou l'était déjà.
pub fn load(path: &str, bridge: Bridge, prelude: &str, startup: &str) -> bool {
    let mut l = LOADED.lock().unwrap_or_else(|e| e.into_inner());
    if l.is_some() {
        return true;
    }
    #[cfg(windows)]
    {
        if let Some(v) = imp::load(path, bridge, prelude, startup) {
            *l = Some(v);
            return true;
        }
    }
    #[cfg(not(windows))]
    let _ = (path, bridge, prelude, startup);
    false
}

/// Appelle `_obsrs.entry(payload)` avec le verrou de Python ; `None` si
/// Python n'est pas chargé ou si l'appel a levé (l'erreur est écrite sur
/// `sys.stderr`, comme `PyErr_Print`).
pub fn entry(payload: &str) -> Option<String> {
    if !loaded() {
        return None;
    }
    #[cfg(windows)]
    {
        imp::entry(payload)
    }
    #[cfg(not(windows))]
    {
        let _ = payload;
        None
    }
}

/// Lance `f` sans tenir le verrou de Python (`Py_BEGIN_ALLOW_THREADS`) :
/// à appeler depuis le pont, où le verrou est tenu.
pub fn allow_threads<R>(f: impl FnOnce() -> R) -> R {
    #[cfg(windows)]
    {
        imp::allow_threads(f)
    }
    #[cfg(not(windows))]
    {
        f()
    }
}

#[cfg(windows)]
mod imp {
    use super::Bridge;
    use std::ffi::{c_char, c_int, c_void};
    use std::path::Path;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicPtr, Ordering};

    type Obj = *mut c_void;
    type Handle = *mut c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryExW(name: *const u16, file: Handle, flags: u32) -> Handle;
        fn GetProcAddress(module: Handle, name: *const c_char) -> *mut c_void;
    }

    const LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR: u32 = 0x0000_0100;
    const LOAD_LIBRARY_SEARCH_DEFAULT_DIRS: u32 = 0x0000_1000;
    /// `PY_MINOR_VERSION_MAX`
    const MINOR_MAX: u32 = 12;
    const METH_VARARGS: c_int = 1;

    type CFunc = unsafe extern "C" fn(Obj, Obj) -> Obj;

    #[repr(C)]
    struct MethodDef {
        name: *const c_char,
        meth: Option<CFunc>,
        flags: c_int,
        doc: *const c_char,
    }

    /// Fonctions de l'API C prises dans la DLL (`IMPORT_FUNC`).
    struct Api {
        set_home: unsafe extern "C" fn(*const u16),
        initialize: unsafe extern "C" fn(),
        is_initialized: unsafe extern "C" fn() -> c_int,
        set_argv: unsafe extern "C" fn(c_int, *mut *mut u16),
        run_simple: unsafe extern "C" fn(*const c_char, *mut c_void) -> c_int,
        add_module: unsafe extern "C" fn(*const c_char) -> Obj,
        cfunction_new: unsafe extern "C" fn(*mut MethodDef, Obj, Obj) -> Obj,
        set_attr: unsafe extern "C" fn(Obj, *const c_char, Obj) -> c_int,
        get_attr: unsafe extern "C" fn(Obj, *const c_char) -> Obj,
        from_utf8: unsafe extern "C" fn(*const c_char, isize) -> Obj,
        as_utf8: unsafe extern "C" fn(Obj, *mut isize) -> *const c_char,
        tuple_new: unsafe extern "C" fn(isize) -> Obj,
        tuple_set: unsafe extern "C" fn(Obj, isize, Obj) -> c_int,
        tuple_get: unsafe extern "C" fn(Obj, isize) -> Obj,
        call: unsafe extern "C" fn(Obj, Obj) -> Obj,
        decref: unsafe extern "C" fn(Obj),
        err_print: unsafe extern "C" fn(),
        gil_ensure: unsafe extern "C" fn() -> c_int,
        gil_release: unsafe extern "C" fn(c_int),
        save_thread: unsafe extern "C" fn() -> *mut c_void,
        restore_thread: unsafe extern "C" fn(*mut c_void),
    }

    static API: OnceLock<Api> = OnceLock::new();
    static BRIDGE: OnceLock<Bridge> = OnceLock::new();
    /// `_obsrs.entry`, gardé pour toute la vie du processus.
    static ENTRY: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    fn open(path: &Path) -> Option<Handle> {
        use std::os::windows::ffi::OsStrExt;
        let w: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY : chemin terminé par un zéro ; les dépendances (runtime
        // C) sont cherchées dans le dossier de Python.
        let h = unsafe {
            LoadLibraryExW(
                w.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
            )
        };
        (!h.is_null()).then_some(h)
    }

    /// Adresse d'un symbole vue comme le pointeur de fonction `T`.
    ///
    /// # Safety
    /// `T` est le type de pointeur de fonction du symbole.
    unsafe fn cast<T: Copy>(p: *mut c_void) -> T {
        assert_eq!(std::mem::size_of::<T>(), std::mem::size_of::<*mut c_void>());
        // SAFETY : voir la fonction ; tailles égales vérifiées.
        unsafe { std::mem::transmute_copy::<*mut c_void, T>(&p) }
    }

    /// `import_python` : `python312.dll`, puis 311… jusqu'à 36.
    fn import(path: &str) -> Option<(Api, u32)> {
        let mut dir = path.replace('\\', "/");
        if !dir.is_empty() {
            dir.push('/');
        }
        let mut lib = None;
        let mut minor = MINOR_MAX;
        while minor > 5 {
            let candidate = format!("{dir}python3{minor}.dll");
            if Path::new(&candidate).exists()
                && let Some(h) = open(Path::new(&candidate))
            {
                lib = Some(h);
                break;
            }
            minor -= 1;
        }
        let Some(lib) = lib else {
            log::warn!("[Python] Could not load library: {dir}");
            return None;
        };
        macro_rules! sym {
            ($name:literal) => {{
                let c = concat!($name, "\0");
                // SAFETY : module chargé, nom terminé par un zéro.
                let p = unsafe { GetProcAddress(lib, c.as_ptr().cast()) };
                if p.is_null() {
                    log::warn!("[Python] Failed to import: {}", $name);
                    return None;
                }
                // SAFETY : le symbole est la fonction de l'API C de Python
                // de ce nom, dont la signature est celle du champ.
                unsafe { cast(p) }
            }};
        }
        let api = Api {
            set_home: sym!("Py_SetPythonHome"),
            initialize: sym!("Py_Initialize"),
            is_initialized: sym!("Py_IsInitialized"),
            set_argv: sym!("PySys_SetArgv"),
            run_simple: sym!("PyRun_SimpleStringFlags"),
            add_module: sym!("PyImport_AddModule"),
            cfunction_new: sym!("PyCFunction_NewEx"),
            set_attr: sym!("PyObject_SetAttrString"),
            get_attr: sym!("PyObject_GetAttrString"),
            from_utf8: sym!("PyUnicode_FromStringAndSize"),
            as_utf8: sym!("PyUnicode_AsUTF8AndSize"),
            tuple_new: sym!("PyTuple_New"),
            tuple_set: sym!("PyTuple_SetItem"),
            tuple_get: sym!("PyTuple_GetItem"),
            call: sym!("PyObject_CallObject"),
            decref: sym!("Py_DecRef"),
            err_print: sym!("PyErr_Print"),
            gil_ensure: sym!("PyGILState_Ensure"),
            gil_release: sym!("PyGILState_Release"),
            save_thread: sym!("PyEval_SaveThread"),
            restore_thread: sym!("PyEval_RestoreThread"),
        };
        Some((api, minor))
    }

    /// Texte d'un objet `str` (`None` si ce n'en est pas un : l'erreur de
    /// Python reste posée).
    ///
    /// # Safety
    /// Verrou de Python tenu, `o` objet vivant.
    unsafe fn text(api: &Api, o: Obj) -> Option<String> {
        let mut n: isize = 0;
        // SAFETY : voir la fonction.
        let p = unsafe { (api.as_utf8)(o, &mut n) };
        if p.is_null() {
            return None;
        }
        // SAFETY : Python garantit `n` octets UTF-8 à `p`.
        let b = unsafe { std::slice::from_raw_parts(p.cast::<u8>(), n.max(0) as usize) };
        Some(String::from_utf8_lossy(b).into_owned())
    }

    /// `_obsrs.call(texte)` : la réponse du pont, en texte.
    unsafe extern "C" fn call(_module: Obj, args: Obj) -> Obj {
        let Some(api) = API.get() else { return std::ptr::null_mut() };
        // SAFETY : Python appelle avec le verrou tenu et un tuple.
        let a0 = unsafe { (api.tuple_get)(args, 0) };
        if a0.is_null() {
            return std::ptr::null_mut();
        }
        // SAFETY : objet emprunté au tuple, verrou tenu.
        let Some(req) = (unsafe { text(api, a0) }) else { return std::ptr::null_mut() };
        let out = match BRIDGE.get() {
            Some(b) => std::panic::catch_unwind(|| b(&req))
                .unwrap_or_else(|_| r#"{"err":"obspython : erreur interne"}"#.to_owned()),
            None => r#"{"err":"obspython : pont absent"}"#.to_owned(),
        };
        // SAFETY : octets UTF-8 et leur longueur.
        unsafe { (api.from_utf8)(out.as_ptr().cast(), out.len() as isize) }
    }

    pub(super) fn load(path: &str, bridge: Bridge, prelude: &str, startup: &str) -> Option<(u32, u32)> {
        if API.get().is_some() {
            // Python déjà démarré par un essai qui a échoué plus loin :
            // `Py_Initialize` ne se refait pas.
            return None;
        }
        let (api, minor) = import(path)?;
        let api = API.get_or_init(|| api);
        let _ = BRIDGE.set(bridge);
        // SAFETY : appels de l'API C de Python dans l'ordre de
        // `obs_scripting_load_python`, sur ce fil, avant tout autre.
        unsafe {
            if !path.is_empty() {
                // `home_path` reste valable tant que Python tourne.
                let home: &'static [u16] = Box::leak(wide(path).into_boxed_slice());
                (api.set_home)(home.as_ptr());
            }
            (api.initialize)();
            if (api.is_initialized)() == 0 {
                return None;
            }
            let arg0: &'static mut [u16] = Box::leak(vec![0u16].into_boxed_slice());
            let mut argv = [arg0.as_mut_ptr(), std::ptr::null_mut()];
            (api.set_argv)(1, argv.as_mut_ptr());

            let ok = install(api, prelude);
            let loaded = ok && {
                let s = std::ffi::CString::new(startup).unwrap_or_default();
                (api.run_simple)(s.as_ptr(), std::ptr::null_mut()) == 0
            };
            if !ok {
                log::warn!("[Python] Error importing obspython.py', unloading obs-python");
                log::warn!("[Python] Failed to load python plugin");
            }
            // `PyEval_ReleaseThread(PyGILState_GetThisThreadState())`
            (api.save_thread)();
            loaded.then_some((3, minor))
        }
    }

    /// Module `_obsrs` (fonction `call`), puis le prélude qui crée
    /// `obspython` et `_obsrs.entry`.
    ///
    /// # Safety
    /// Python initialisé, verrou tenu.
    unsafe fn install(api: &Api, prelude: &str) -> bool {
        // SAFETY : voir la fonction ; les noms sont terminés par un zéro et
        // la définition de méthode vit toute la vie du processus.
        unsafe {
            let m = (api.add_module)(c"_obsrs".as_ptr());
            if m.is_null() {
                (api.err_print)();
                return false;
            }
            let def: &'static mut MethodDef = Box::leak(Box::new(MethodDef {
                name: c"call".as_ptr(),
                meth: Some(call),
                flags: METH_VARARGS,
                doc: std::ptr::null(),
            }));
            let f = (api.cfunction_new)(def, std::ptr::null_mut(), std::ptr::null_mut());
            if f.is_null() || (api.set_attr)(m, c"call".as_ptr(), f) != 0 {
                (api.err_print)();
                return false;
            }
            (api.decref)(f);
            let Ok(code) = std::ffi::CString::new(prelude) else { return false };
            if (api.run_simple)(code.as_ptr(), std::ptr::null_mut()) != 0 {
                return false;
            }
            let e = (api.get_attr)(m, c"entry".as_ptr());
            if e.is_null() {
                (api.err_print)();
                return false;
            }
            ENTRY.store(e, Ordering::Release);
            true
        }
    }

    pub(super) fn allow_threads<R>(f: impl FnOnce() -> R) -> R {
        let Some(api) = API.get() else { return f() };
        // SAFETY : appelé avec le verrou tenu (depuis `_obsrs.call`) ; il
        // est rendu puis repris sur ce même fil.
        let ts = unsafe { (api.save_thread)() };
        let r = f();
        // SAFETY : état de fil rendu par `PyEval_SaveThread` juste avant.
        unsafe { (api.restore_thread)(ts) };
        r
    }

    pub(super) fn entry(payload: &str) -> Option<String> {
        let api = API.get()?;
        let f = ENTRY.load(Ordering::Acquire);
        if f.is_null() {
            return None;
        }
        // SAFETY : Python est chargé ; le verrou est pris pour l'appel et
        // rendu après, `f` vit toute la vie du processus.
        unsafe {
            let g = (api.gil_ensure)();
            let s = (api.from_utf8)(payload.as_ptr().cast(), payload.len() as isize);
            let t = (api.tuple_new)(1);
            let mut out = None;
            if !s.is_null() && !t.is_null() && (api.tuple_set)(t, 0, s) == 0 {
                let r = (api.call)(f, t);
                if r.is_null() {
                    (api.err_print)();
                } else {
                    out = text(api, r);
                    if out.is_none() {
                        (api.err_print)();
                    }
                    (api.decref)(r);
                }
            } else {
                (api.err_print)();
            }
            if !t.is_null() {
                (api.decref)(t);
            }
            (api.gil_release)(g);
            out
        }
    }
}
