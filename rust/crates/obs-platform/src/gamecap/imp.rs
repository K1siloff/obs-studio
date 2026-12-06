//! Partie Windows de la capture de jeu : objets nommés du crochet,
//! injection, tube de journal, textures partagées.

use super::{Files, Format, GraphicsOffsets, convert};
use crate::capture::WindowInfo;
use crate::screen::{ColorSpace, Frame};
use core::ffi::c_void;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, HANDLE, HWND, INVALID_HANDLE_VALUE, LocalFree, POINT, RECT, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, OpenFileMappingW, PAGE_READWRITE,
    UnmapViewOfFile, VirtualAllocEx, VirtualFreeEx,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateMutexW, CreateProcessW, CreateRemoteThread, GetExitCodeProcess, GetExitCodeThread,
    IsWow64Process, OpenEventW, OpenMutexW, OpenProcess, OpenProcessToken, PROCESS_INFORMATION, ReleaseMutex,
    STARTUPINFOW, SetEvent, WaitForMultipleObjects, WaitForSingleObject,
};

const SYNCHRONIZE: u32 = 0x0010_0000;
const EVENT_MODIFY_STATE: u32 = 0x0002;
const PROCESS_QUERY_INFORMATION: u32 = 0x0400;
const PROCESS_ALL_ACCESS: u32 = 0x001F_FFFF;
const FILE_MAP_WRITE: u32 = 0x0002;
const FILE_MAP_READ: u32 = 0x0004;
const FILE_MAP_ALL_ACCESS: u32 = 0x000F_001F;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const TOKEN_QUERY: u32 = 0x0008;
const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_IO_PENDING: u32 = 997;

/// `struct hook_info` (`#pragma pack(8)`, 648 octets).
#[repr(C)]
struct HookInfo {
    hook_ver_major: u32,
    hook_ver_minor: u32,
    kind: u32,
    window: u32,
    format: u32,
    cx: u32,
    cy: u32,
    unused_base_cx: u32,
    unused_base_cy: u32,
    pitch: u32,
    map_id: u32,
    map_size: u32,
    flip: bool,
    frame_interval: u64,
    unused_use_scale: bool,
    force_shmem: bool,
    capture_overlay: bool,
    allow_srgb_alias: bool,
    offsets: GraphicsOffsets,
    reserved: [u32; 126],
}
const _: () = assert!(size_of::<HookInfo>() == 648);

/// `struct shmem_data`
#[repr(C)]
struct ShmemData {
    last_tex: i32,
    tex1_offset: u32,
    tex2_offset: u32,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub(crate) fn last_error() -> u32 {
    // SAFETY : sans argument.
    unsafe { GetLastError() }
}

fn close(h: &mut HANDLE) {
    if !h.is_null() {
        if *h != INVALID_HANDLE_VALUE {
            // SAFETY : poignée ouverte par ce module.
            unsafe { CloseHandle(*h) };
        }
        *h = null_mut();
    }
}

/// `object_signalled`
fn signalled(h: HANDLE) -> bool {
    // SAFETY : poignée valide ou nulle.
    !h.is_null() && unsafe { WaitForSingleObject(h, 0) } == WAIT_OBJECT_0
}

// ---------------------------------------------------------------------------
// Objets des applications du Store (`app-helpers.c`, `nt-stuff.c`)

#[repr(C)]
struct UnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: *mut u16,
}

#[repr(C)]
struct ObjectAttributes {
    length: u32,
    root_directory: HANDLE,
    object_name: *mut UnicodeString,
    attributes: u32,
    security_descriptor: *mut c_void,
    security_quality_of_service: *mut c_void,
}

type NtOpen = unsafe extern "system" fn(*mut HANDLE, u32, *mut ObjectAttributes) -> i32;
type NtCreateMutant = unsafe extern "system" fn(*mut HANDLE, u32, *mut ObjectAttributes, u8) -> i32;
type NtQuerySystemInformation = unsafe extern "system" fn(u32, *mut c_void, u32, *mut u32) -> i32;
type RtlNtStatusToDosError = unsafe extern "system" fn(i32) -> u32;

fn nt_func(name: &str) -> Option<unsafe extern "system" fn() -> isize> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let ntdll = wide("ntdll");
    let name = std::ffi::CString::new(name).ok()?;
    // SAFETY : ntdll est toujours chargée.
    unsafe { GetProcAddress(GetModuleHandleW(ntdll.as_ptr()), name.as_ptr() as *const u8) }
}

fn nt_set_last_error(status: i32) {
    if let Some(f) = nt_func("RtlNtStatusToDosError") {
        // SAFETY : signature de `RtlNtStatusToDosError`.
        unsafe {
            let f: RtlNtStatusToDosError =
                std::mem::transmute::<unsafe extern "system" fn() -> isize, RtlNtStatusToDosError>(f);
            windows_sys::Win32::Foundation::SetLastError(f(status));
        }
    }
}

/// `nt_open_mutex`, `nt_open_event`, `nt_open_map`, `nt_create_mutex`
fn nt_open(func: &str, access: u32, path: &str, create: bool) -> HANDLE {
    let Some(f) = nt_func(func) else { return null_mut() };
    let mut name: Vec<u16> = path.encode_utf16().collect();
    let len = (name.len() * 2) as u16;
    let mut us = UnicodeString { length: len, maximum_length: len, buffer: name.as_mut_ptr() };
    let mut attr = ObjectAttributes {
        length: size_of::<ObjectAttributes>() as u32,
        root_directory: null_mut(),
        object_name: &mut us,
        attributes: 0,
        security_descriptor: null_mut(),
        security_quality_of_service: null_mut(),
    };
    let mut h: HANDLE = null_mut();
    // SAFETY : signatures de `NtOpenMutant` / `NtOpenEvent` /
    // `NtOpenSection` / `NtCreateMutant`, structures locales.
    let status = unsafe {
        if create {
            let f: NtCreateMutant = std::mem::transmute::<unsafe extern "system" fn() -> isize, NtCreateMutant>(f);
            f(&mut h, access, &mut attr, 0)
        } else {
            let f: NtOpen = std::mem::transmute::<unsafe extern "system" fn() -> isize, NtOpen>(f);
            f(&mut h, access, &mut attr)
        }
    };
    if status >= 0 {
        return h;
    }
    nt_set_last_error(status);
    null_mut()
}

fn app_path(sid: &str, name: &str) -> String {
    // SAFETY : sans argument.
    let session = unsafe { windows_sys::Win32::System::RemoteDesktop::WTSGetActiveConsoleSessionId() };
    format!("\\Sessions\\{session}\\AppContainerNamedObjects\\{sid}\\{name}")
}

/// `is_app`
fn is_app(process: HANDLE) -> bool {
    use windows_sys::Win32::Security::{GetTokenInformation, TokenIsAppContainer};
    let mut token: HANDLE = null_mut();
    let mut ret: u32 = 0;
    // SAFETY : jeton du processus, refermé ici.
    unsafe {
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) != 0 {
            let mut size = 0;
            if GetTokenInformation(token, TokenIsAppContainer, &mut ret as *mut u32 as *mut c_void, 4, &mut size) == 0 {
                log::error!("is_app GetTokenInformation failed: 0x{:08X}", GetLastError());
            }
            CloseHandle(token);
        }
    }
    ret != 0
}

/// `get_app_sid`
fn app_sid(process: HANDLE) -> Option<String> {
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_APPCONTAINER_INFORMATION, TokenAppContainerSid};
    let mut token: HANDLE = null_mut();
    let mut out = None;
    // SAFETY : tampon assez grand pour le SID (`GetSidLengthRequired(12)`),
    // chaîne libérée par `LocalFree`.
    unsafe {
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) != 0 {
            let mut buf = vec![0u64; 16];
            let mut size = 0;
            if GetTokenInformation(token, TokenAppContainerSid, buf.as_mut_ptr() as *mut c_void, 128, &mut size) != 0 {
                let info = &*(buf.as_ptr() as *const TOKEN_APPCONTAINER_INFORMATION);
                let mut s: *mut u16 = null_mut();
                if ConvertSidToStringSidW(info.TokenAppContainer, &mut s) != 0 && !s.is_null() {
                    let mut n = 0;
                    while *s.add(n) != 0 {
                        n += 1;
                    }
                    out = Some(String::from_utf16_lossy(std::slice::from_raw_parts(s, n)));
                    LocalFree(s as *mut c_void);
                }
            }
            CloseHandle(token);
        }
    }
    out
}

/// Objets nommés d'un processus (préfixe de l'`AppContainer` d'une
/// application du Store).
#[derive(Clone, Default)]
struct Names {
    pid: u32,
    sid: Option<String>,
}

impl Names {
    fn event(&self, name: &str) -> HANDLE {
        let n = format!("{name}{}", self.pid);
        match &self.sid {
            Some(s) => nt_open("NtOpenEvent", EVENT_MODIFY_STATE | SYNCHRONIZE, &app_path(s, &n), false),
            // SAFETY : nom terminé par un zéro.
            None => unsafe { OpenEventW(EVENT_MODIFY_STATE | SYNCHRONIZE, 0, wide(&n).as_ptr()) },
        }
    }

    fn mutex(&self, name: &str) -> HANDLE {
        let n = format!("{name}{}", self.pid);
        match &self.sid {
            Some(s) => nt_open("NtOpenMutant", SYNCHRONIZE, &app_path(s, &n), false),
            // SAFETY : nom terminé par un zéro.
            None => unsafe { OpenMutexW(SYNCHRONIZE, 0, wide(&n).as_ptr()) },
        }
    }

    fn map(&self, name: &str, id: u32) -> HANDLE {
        let n = format!("{name}{id}");
        match &self.sid {
            Some(s) => nt_open("NtOpenSection", FILE_MAP_READ | FILE_MAP_WRITE, &app_path(s, &n), false),
            // SAFETY : nom terminé par un zéro.
            None => unsafe { OpenFileMappingW(FILE_MAP_READ | FILE_MAP_WRITE, 0, wide(&n).as_ptr()) },
        }
    }

    fn create_mutex(&self, name: &str) -> HANDLE {
        let n = format!("{name}{}", self.pid);
        match &self.sid {
            Some(s) => nt_open("NtCreateMutant", SYNCHRONIZE, &app_path(s, &n), true),
            // SAFETY : nom terminé par un zéro.
            None => unsafe { CreateMutexW(null(), 0, wide(&n).as_ptr()) },
        }
    }
}

// ---------------------------------------------------------------------------
// Tube de journal (`ipc_pipe_server_t`)

struct Pipe {
    stop: HANDLE,
    thread: Option<std::thread::JoinHandle<()>>,
}

// SAFETY : l'événement d'arrêt sert à tous les fils.
unsafe impl Send for Pipe {}

struct Raw(HANDLE, HANDLE, HANDLE, Box<windows_sys::Win32::System::IO::OVERLAPPED>);
// SAFETY : poignées passées au fil du tube, qui les ferme.
unsafe impl Send for Raw {}

impl Pipe {
    /// `ipc_pipe_server_start` : `\\.\pipe\<name>`, messages lus par un fil
    /// et écrits au journal (`pipe_log`).
    fn start(name: &str, source: &str) -> Option<Self> {
        use windows_sys::Win32::Security::{
            InitializeSecurityDescriptor, SECURITY_ATTRIBUTES, SECURITY_DESCRIPTOR, SetSecurityDescriptorDacl,
        };
        use windows_sys::Win32::System::IO::OVERLAPPED;
        use windows_sys::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeA};
        // SAFETY : objets créés ici ; le descripteur de sécurité vit
        // jusqu'à la création du tube.
        unsafe {
            let ready = CreateEventW(null(), 0, 0, null());
            let stop = CreateEventW(null(), 0, 0, null());
            if ready.is_null() || stop.is_null() {
                let (mut r, mut s) = (ready, stop);
                close(&mut r);
                close(&mut s);
                return None;
            }
            let mut sd: SECURITY_DESCRIPTOR = std::mem::zeroed();
            let psd = &mut sd as *mut SECURITY_DESCRIPTOR as *mut c_void;
            let ok = InitializeSecurityDescriptor(psd, 1) != 0 && SetSecurityDescriptorDacl(psd, 1, null(), 0) != 0;
            let sa = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: psd,
                bInheritHandle: 0,
            };
            let full = std::ffi::CString::new(format!("\\\\.\\pipe\\{name}")).ok()?;
            // PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED ;
            // PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT.
            let handle = if ok {
                CreateNamedPipeA(full.as_ptr() as *const u8, 0x3 | 0x4000_0000, 0x4 | 0x2, 1, 1024, 1024, 0, &sa)
            } else {
                INVALID_HANDLE_VALUE
            };
            let fail = |mut h: HANDLE| {
                let (mut r, mut s) = (ready, stop);
                close(&mut h);
                close(&mut r);
                close(&mut s);
                None
            };
            if handle == INVALID_HANDLE_VALUE {
                return fail(null_mut());
            }
            let mut overlap: Box<OVERLAPPED> = Box::new(std::mem::zeroed());
            overlap.hEvent = ready;
            if ConnectNamedPipe(handle, &mut *overlap) == 0 && GetLastError() != ERROR_IO_PENDING {
                return fail(handle);
            }
            let raw = Raw(handle, ready, stop, overlap);
            let source = source.to_owned();
            let thread = std::thread::Builder::new().name("obs-rs tube du crochet".into()).spawn(move || {
                let raw = raw;
                pipe_thread(raw.0, raw.1, raw.2, raw.3, &source);
            });
            match thread {
                Ok(t) => Some(Self { stop, thread: Some(t) }),
                Err(_) => None,
            }
        }
    }
}

/// `ipc_pipe_internal_server_thread`
// La structure OVERLAPPED de `ConnectNamedPipe` (déjà en cours) doit
// garder son adresse : elle reste dans sa boîte.
#[allow(clippy::boxed_local)]
fn pipe_thread(
    handle: HANDLE,
    ready: HANDLE,
    stop: HANDLE,
    mut overlap: Box<windows_sys::Win32::System::IO::OVERLAPPED>,
    source: &str,
) {
    use windows_sys::Win32::Storage::FileSystem::ReadFile;
    use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult};
    let mut buf = [0u8; 1024];
    let mut data: Vec<u8> = Vec::new();
    // SAFETY : la structure OVERLAPPED et le tampon vivent jusqu'à la fin
    // des lectures (annulées puis attendues avant de sortir).
    unsafe {
        let handles = [ready, stop];
        if WaitForMultipleObjects(2, handles.as_ptr(), 0, u32::MAX) == WAIT_OBJECT_0 {
            loop {
                let ok = ReadFile(handle, buf.as_mut_ptr(), buf.len() as u32, null_mut(), &mut *overlap) != 0;
                if !ok && GetLastError() != ERROR_IO_PENDING {
                    break;
                }
                if WaitForMultipleObjects(2, handles.as_ptr(), 0, u32::MAX) != WAIT_OBJECT_0 {
                    break;
                }
                let mut bytes = 0u32;
                if GetOverlappedResult(handle, &*overlap, &mut bytes, 1) == 0 || bytes == 0 {
                    break;
                }
                data.extend_from_slice(&buf[..bytes as usize]);
                let end = data.iter().position(|&b| b == 0).unwrap_or(data.len());
                log::info!("[game-capture: '{source}'] {}", String::from_utf8_lossy(&data[..end]));
                data.clear();
            }
        }
        if CancelIoEx(handle, &*overlap) != 0 {
            let mut bytes = 0u32;
            GetOverlappedResult(handle, &*overlap, &mut bytes, 1);
        }
        let (mut h, mut r, mut s) = (handle, ready, stop);
        close(&mut h);
        close(&mut r);
        // L'événement d'arrêt est fermé par `Drop`, après `join`.
        let _ = &mut s;
    }
}

impl Drop for Pipe {
    /// `ipc_pipe_server_free`
    fn drop(&mut self) {
        // SAFETY : événement vivant jusqu'à la fin du fil.
        unsafe { SetEvent(self.stop) };
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        close(&mut self.stop);
    }
}

// ---------------------------------------------------------------------------
// D3D11 : texture partagée du crochet

struct Shtex {
    context: windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext,
    shared: windows::Win32::Graphics::Direct3D11::ID3D11Texture2D,
    staging: windows::Win32::Graphics::Direct3D11::ID3D11Texture2D,
    format: Format,
    width: u32,
    height: u32,
}

/// Périphériques D3D11 : celui de la carte par défaut, puis chaque carte
/// (la texture du jeu n'est partageable que sur sa carte).
fn devices()
-> Vec<(windows::Win32::Graphics::Direct3D11::ID3D11Device, windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext)>
{
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN};
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice,
    };
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory1};
    let mut out = Vec::new();
    let create = |adapter: Option<&IDXGIAdapter>| {
        let mut device = None;
        let mut context = None;
        let kind = if adapter.is_some() { D3D_DRIVER_TYPE_UNKNOWN } else { D3D_DRIVER_TYPE_HARDWARE };
        // SAFETY : sorties locales.
        unsafe {
            D3D11CreateDevice(
                adapter,
                kind,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .ok()?;
        }
        Some((device?, context?))
    };
    if let Some(d) = create(None) {
        out.push(d);
    }
    // SAFETY : énumération COM ordinaire.
    unsafe {
        if let Ok(f) = CreateDXGIFactory1::<IDXGIFactory1>() {
            let mut i = 0;
            while let Ok(a) = f.EnumAdapters(i) {
                if let Some(d) = create(Some(&a)) {
                    out.push(d);
                }
                i += 1;
            }
        }
    }
    out
}

impl Shtex {
    /// `gs_texture_open_shared`
    fn open(handle: u32) -> Option<Self> {
        use windows::Win32::Foundation::HANDLE as WHANDLE;
        use windows::Win32::Graphics::Direct3D11::{
            D3D11_CPU_ACCESS_READ, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, ID3D11Texture2D,
        };
        use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
        for (device, context) in devices() {
            let mut shared: Option<ID3D11Texture2D> = None;
            // SAFETY : poignée de partage donnée par le crochet.
            if unsafe { device.OpenSharedResource(WHANDLE(handle as usize as *mut c_void), &mut shared) }.is_err() {
                continue;
            }
            let Some(shared) = shared else { continue };
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            // SAFETY : texture ouverte.
            unsafe { shared.GetDesc(&mut desc) };
            let format = Format::from_dxgi(desc.Format.0 as u32)?;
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
            let mut staging: Option<ID3D11Texture2D> = None;
            // SAFETY : description locale.
            if unsafe { device.CreateTexture2D(&sd, None, Some(&mut staging)) }.is_err() {
                return None;
            }
            return Some(Self { context, shared, staging: staging?, format, width: desc.Width, height: desc.Height });
        }
        None
    }

    fn read(&self, flip: bool, pq: bool) -> Option<Frame> {
        use windows::Win32::Graphics::Direct3D11::{D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE};
        // SAFETY : la texture de transfert est lue entre `Map` et `Unmap`.
        unsafe {
            self.context.CopyResource(&self.staging, &self.shared);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut map)).ok()?;
            let pitch = map.RowPitch as usize;
            let len = pitch * (self.height as usize - 1) + self.width as usize * self.format.bpp();
            let src = std::slice::from_raw_parts(map.pData as *const u8, len);
            let f = convert(src, pitch, self.width, self.height, self.format, flip, pq);
            self.context.Unmap(&self.staging, 0);
            f
        }
    }
}

// ---------------------------------------------------------------------------
// Le crochet

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CaptureResult {
    Fail,
    Retry,
    Success,
}

pub(crate) struct InitArgs<'a> {
    pub name: &'a str,
    pub files: &'a Files,
    pub window: isize,
    pub thread_id: u32,
    pub process_id: u32,
    pub exe: &'a str,
    pub anticheat: bool,
    pub offsets: (GraphicsOffsets, GraphicsOffsets),
    pub force_shmem: bool,
    pub capture_overlays: bool,
    pub limit_framerate: bool,
    pub fps: (u32, u32),
    pub retrying: &'a mut i32,
}

/// Poignées et vues de `struct game_capture`.
pub(crate) struct Hook {
    names: Names,
    injector_process: HANDLE,
    keepalive_mutex: HANDLE,
    hook_init: HANDLE,
    hook_restart: HANDLE,
    hook_stop: HANDLE,
    hook_ready: HANDLE,
    hook_exit: HANDLE,
    hook_data_map: HANDLE,
    global_hook_info_map: HANDLE,
    target_process: HANDLE,
    texture_mutexes: [HANDLE; 2],
    global_hook_info: *mut HookInfo,
    data: *mut u8,
    pipe: Option<Pipe>,
    window: isize,
    process_is_64bit: bool,
    shtex: Option<Shtex>,
    memory: Option<(Format, u32, u32, u32)>,
    pq: bool,
}

// SAFETY : poignées et vues utilisées par un seul fil à la fois.
unsafe impl Send for Hook {}

impl Default for Hook {
    fn default() -> Self {
        Self {
            names: Names::default(),
            injector_process: null_mut(),
            keepalive_mutex: null_mut(),
            hook_init: null_mut(),
            hook_restart: null_mut(),
            hook_stop: null_mut(),
            hook_ready: null_mut(),
            hook_exit: null_mut(),
            hook_data_map: null_mut(),
            global_hook_info_map: null_mut(),
            target_process: null_mut(),
            texture_mutexes: [null_mut(); 2],
            global_hook_info: null_mut(),
            data: null_mut(),
            pipe: None,
            window: 0,
            process_is_64bit: true,
            shtex: None,
            memory: None,
            pq: false,
        }
    }
}

fn info(name: &str, msg: &str) {
    log::info!("[game-capture: '{name}'] {msg}");
}

fn warn(name: &str, msg: &str) {
    log::warn!("[game-capture: '{name}'] {msg}");
}

const STOP_BEING_BAD: &str = "  This is most likely due to security software. Please make sure that the OBS installation folder is excluded/ignored in the settings of the security software you are using.";

/// `check_file_integrity`
fn check_file_integrity(name: &str, file: &std::path::Path, what: &str) -> bool {
    match std::fs::File::open(file) {
        Ok(_) => true,
        Err(e) => {
            let f = file.display();
            match e.raw_os_error().map(|c| c as u32) {
                Some(ERROR_FILE_NOT_FOUND) => {
                    warn(name, &format!("Game capture file '{f}' not found.{STOP_BEING_BAD}"))
                }
                Some(ERROR_ACCESS_DENIED) => {
                    warn(name, &format!("Game capture file '{f}' could not be loaded.{STOP_BEING_BAD}"))
                }
                Some(c) => warn(name, &format!("Game capture file '{f}' could not be loaded: {c}.{STOP_BEING_BAD}")),
                None => warn(name, &format!("Game capture {what} not found.{STOP_BEING_BAD}")),
            }
            false
        }
    }
}

/// `is_64bit_process`
fn is_64bit_process(process: HANDLE) -> bool {
    let mut x86 = 1;
    // SAFETY : poignée ouverte avec `PROCESS_QUERY_INFORMATION`.
    if unsafe { IsWow64Process(process, &mut x86) } == 0 {
        return false;
    }
    x86 == 0
}

/// `inject_library_obf` : `LoadLibraryW` dans le processus cible.
fn inject_library(process: HANDLE, dll: &[u16]) -> i32 {
    use windows_sys::Win32::System::Diagnostics::Debug::WriteProcessMemory;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    const INJECT_ERROR_INJECT_FAILED: i32 = -1;
    const INJECT_ERROR_UNLIKELY_FAIL: i32 = -2;
    let mut ret = INJECT_ERROR_UNLIKELY_FAIL;
    // SAFETY : mémoire allouée dans la cible pour le chemin, libérée à la
    // fin ; `LoadLibraryW` de kernel32 est à la même adresse dans les
    // processus 64 bits.
    unsafe {
        let k32 = wide("KERNEL32");
        let Some(load) = GetProcAddress(GetModuleHandleW(k32.as_ptr()), c"LoadLibraryW".as_ptr() as *const u8) else {
            return ret;
        };
        let size = dll.len() * 2;
        let mem = VirtualAllocEx(process, null(), size, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
        if mem.is_null() {
            return ret;
        }
        let mut written = 0usize;
        if WriteProcessMemory(process, mem, dll.as_ptr() as *const c_void, size, &mut written) != 0 {
            let start: unsafe extern "system" fn(*mut c_void) -> u32 = std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                unsafe extern "system" fn(*mut c_void) -> u32,
            >(load);
            let mut tid = 0u32;
            let thread = CreateRemoteThread(process, null(), 0, Some(start), mem, 0, &mut tid);
            if !thread.is_null() {
                if WaitForSingleObject(thread, 4000) == WAIT_OBJECT_0 {
                    let mut code = 0u32;
                    GetExitCodeThread(thread, &mut code);
                    ret = if code != 0 { 0 } else { INJECT_ERROR_INJECT_FAILED };
                }
                CloseHandle(thread);
            }
        }
        VirtualFreeEx(process, mem, 0, MEM_RELEASE);
    }
    ret
}

impl Hook {
    /// `stop_capture` (poignées et vues).
    pub(crate) fn stop(&mut self) {
        self.pipe = None;
        if !self.hook_stop.is_null() {
            // SAFETY : événement ouvert.
            unsafe { SetEvent(self.hook_stop) };
        }
        // SAFETY : vues ouvertes par ce module.
        unsafe {
            if !self.global_hook_info.is_null() {
                UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.global_hook_info as *mut c_void });
                self.global_hook_info = null_mut();
            }
            if !self.data.is_null() {
                UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.data as *mut c_void });
                self.data = null_mut();
            }
        }
        self.names.sid = None;
        for h in [
            &mut self.hook_restart,
            &mut self.hook_stop,
            &mut self.hook_ready,
            &mut self.hook_exit,
            &mut self.hook_init,
            &mut self.hook_data_map,
            &mut self.keepalive_mutex,
            &mut self.global_hook_info_map,
            &mut self.target_process,
        ] {
            close(h);
        }
        let [a, b] = &mut self.texture_mutexes;
        close(a);
        close(b);
        self.shtex = None;
        self.memory = None;
    }

    fn info(&self) -> Option<&HookInfo> {
        // SAFETY : vue de 648 octets tant qu'elle est ouverte.
        unsafe { self.global_hook_info.as_ref() }
    }

    pub(crate) fn hook_version(&self) -> (u32, u32) {
        self.info().map_or((0, 0), |i| (i.hook_ver_major, i.hook_ver_minor))
    }

    pub(crate) fn is_memory(&self) -> bool {
        self.info().is_some_and(|i| i.kind == 0)
    }

    pub(crate) fn hook_size(&self) -> (u32, u32) {
        self.info().map_or((0, 0), |i| (i.cx, i.cy))
    }

    pub(crate) fn window(&self) -> isize {
        self.window
    }

    /// Coin de la zone cliente sur l'écran (`ClientToScreen`).
    pub(crate) fn client_origin(&self) -> (i32, i32) {
        use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
        let w = self.info().map(|i| i.window).filter(|&w| w != 0).map_or(self.window, |w| w as isize);
        let mut p = POINT { x: 0, y: 0 };
        // SAFETY : une fenêtre fermée laisse le point à zéro.
        unsafe { ClientToScreen(w as HWND, &mut p) };
        (p.x, p.y)
    }

    pub(crate) fn stop_signalled(&self) -> bool {
        signalled(self.hook_stop)
    }

    pub(crate) fn ready_signalled(&self) -> bool {
        signalled(self.hook_ready)
    }

    /// `hook_ready` ouvert dès que le crochet l'a créé.
    pub(crate) fn open_ready(&mut self) {
        if self.hook_ready.is_null() && self.names.pid != 0 {
            self.hook_ready = self.names.event("CaptureHook_HookReady");
        }
    }

    /// Fin du processus d'injection : son code de sortie.
    pub(crate) fn injector_done(&mut self) -> Option<u32> {
        if !signalled(self.injector_process) {
            return None;
        }
        let mut code = 0u32;
        // SAFETY : processus terminé.
        unsafe { GetExitCodeProcess(self.injector_process, &mut code) };
        close(&mut self.injector_process);
        Some(code)
    }

    /// `capture_valid`
    pub(crate) fn capture_valid(&self) -> bool {
        crate::wincap::is_window(self.window) && !signalled(self.target_process)
    }

    /// `check_foreground_window` : le jeu a le premier plan.
    pub(crate) fn target_in_foreground(&self) -> bool {
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
        let mut pid = 0u32;
        // SAFETY : fenêtre au premier plan, éventuellement nulle.
        unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut pid) };
        pid == self.names.pid
    }

    /// `reset_frame_interval`
    pub(crate) fn reset_frame_interval(&mut self, fps: (u32, u32), limit: bool) {
        // SAFETY : vue ouverte.
        if let Some(i) = unsafe { self.global_hook_info.as_mut() } {
            let mut interval = if fps.0 > 0 { u64::from(fps.1) * 1_000_000_000 / u64::from(fps.0) } else { 0 };
            if !limit {
                interval /= 2;
            }
            i.frame_interval = interval;
        }
    }

    /// `init_hook` (sans les contrôles de `try_hook`).
    pub(crate) fn init(&mut self, a: InitArgs<'_>) -> bool {
        // `open_target_process`
        // SAFETY : poignée gardée jusqu'à `stop`.
        self.target_process = unsafe { OpenProcess(PROCESS_QUERY_INFORMATION | SYNCHRONIZE, 0, a.process_id) };
        if self.target_process.is_null() {
            warn(a.name, &format!("could not open process: {}", a.exe));
            return false;
        }
        self.process_is_64bit = is_64bit_process(self.target_process);
        let app = is_app(self.target_process);
        self.names = Names { pid: a.process_id, sid: if app { app_sid(self.target_process) } else { None } };
        // `init_keepalive`
        self.keepalive_mutex = self.names.create_mutex("CaptureHook_KeepAlive");
        if self.keepalive_mutex.is_null() {
            warn(a.name, &format!("Failed to create keepalive mutex: {}", last_error()));
            return false;
        }
        // `init_pipe`
        self.pipe = Pipe::start(&format!("CaptureHook_Pipe{}", a.process_id), a.name);
        if self.pipe.is_none() {
            warn(a.name, "init_pipe: failed to start pipe");
            return false;
        }
        // `attempt_existing_hook`
        self.hook_restart = self.names.event("CaptureHook_Restart");
        if !self.hook_restart.is_null() {
            log::debug!("[game-capture: '{}'] existing hook found, signaling process: {}", a.name, a.exe);
            // SAFETY : événement ouvert.
            unsafe { SetEvent(self.hook_restart) };
        } else if !self.inject_hook(&a) {
            return false;
        }
        // `init_texture_mutexes`
        self.texture_mutexes =
            [self.names.mutex("CaptureHook_TextureMutex1"), self.names.mutex("CaptureHook_TextureMutex2")];
        if self.texture_mutexes.iter().any(|m| m.is_null()) {
            let e = last_error();
            if e == ERROR_FILE_NOT_FOUND {
                if *a.retrying == 0 {
                    *a.retrying = 2;
                    info(a.name, "hook not loaded yet, retrying..");
                }
            } else {
                warn(a.name, &format!("failed to open texture mutexes: {}", last_error()));
            }
            return false;
        }
        // `init_hook_info`
        self.global_hook_info_map = self.names.map("CaptureHook_HookInfo", a.process_id);
        if self.global_hook_info_map.is_null() {
            warn(a.name, &format!("init_hook_info: get_hook_info failed: {}", last_error()));
            return false;
        }
        // SAFETY : la vue fait la taille de `struct hook_info`.
        let view =
            unsafe { MapViewOfFile(self.global_hook_info_map, FILE_MAP_ALL_ACCESS, 0, 0, size_of::<HookInfo>()) };
        if view.Value.is_null() {
            warn(a.name, &format!("init_hook_info: failed to map data view: {}", last_error()));
            return false;
        }
        self.global_hook_info = view.Value as *mut HookInfo;
        if a.force_shmem {
            warn(a.name, "init_hook_info: user is forcing shared memory (multi-adapter compatibility mode)");
        }
        let shared_ok = !devices().is_empty();
        // SAFETY : vue ouverte ci-dessus.
        if let Some(i) = unsafe { self.global_hook_info.as_mut() } {
            i.offsets = if self.process_is_64bit { a.offsets.1 } else { a.offsets.0 };
            i.capture_overlay = a.capture_overlays;
            i.force_shmem = a.force_shmem;
            i.unused_use_scale = false;
            i.allow_srgb_alias = true;
        }
        self.reset_frame_interval(a.fps, a.limit_framerate);
        if !shared_ok {
            warn(a.name, "init_hook_info: shared texture capture unavailable");
            // SAFETY : vue ouverte.
            if let Some(i) = unsafe { self.global_hook_info.as_mut() } {
                i.force_shmem = true;
            }
        }
        // `init_events`
        for (slot, name, label) in [
            (0, "CaptureHook_Restart", "hook_restart"),
            (1, "CaptureHook_Stop", "hook_stop"),
            (2, "CaptureHook_Initialize", "hook_init"),
            (3, "CaptureHook_HookReady", "hook_ready"),
            (4, "CaptureHook_Exit", "hook_exit"),
        ] {
            let cur = [self.hook_restart, self.hook_stop, self.hook_init, self.hook_ready, self.hook_exit][slot];
            if cur.is_null() {
                let h = self.names.event(name);
                if h.is_null() {
                    warn(a.name, &format!("init_events: failed to get {label} event: {}", last_error()));
                    return false;
                }
                *[
                    &mut self.hook_restart,
                    &mut self.hook_stop,
                    &mut self.hook_init,
                    &mut self.hook_ready,
                    &mut self.hook_exit,
                ][slot] = h;
            }
        }
        // SAFETY : événement ouvert.
        unsafe { SetEvent(self.hook_init) };
        self.window = a.window;
        true
    }

    /// `inject_hook`
    fn inject_hook(&mut self, a: &InitArgs<'_>) -> bool {
        let b64 = self.process_is_64bit;
        let inject = a.files.inject_helper(b64);
        let hook = a.files.hook_path(b64);
        if !check_file_integrity(a.name, &inject, "inject helper")
            || !check_file_integrity(a.name, &hook, "graphics hook")
        {
            return false;
        }
        let use_anticheat = a.anticheat && self.names.sid.is_none();
        if b64 && !use_anticheat {
            info(a.name, "using direct hook");
            self.hook_direct(a, &hook)
        } else {
            info(a.name, &format!("using helper ({} hook)", if use_anticheat { "compatibility" } else { "direct" }));
            self.create_inject_process(a, &inject, &hook, use_anticheat)
        }
    }

    /// `hook_direct`
    fn hook_direct(&self, a: &InitArgs<'_>, hook: &std::path::Path) -> bool {
        let abs = std::path::absolute(hook).unwrap_or_else(|_| hook.to_owned());
        let path: Vec<u16> = abs.as_os_str().encode_wide_z();
        // SAFETY : poignée refermée ici.
        let process = unsafe { OpenProcess(PROCESS_ALL_ACCESS, 0, a.process_id) };
        if process.is_null() {
            warn(a.name, &format!("hook_direct: could not open process: {} ({})", a.exe, last_error()));
            return false;
        }
        let ret = inject_library(process, &path);
        // SAFETY : poignée ouverte ci-dessus.
        unsafe { CloseHandle(process) };
        if ret != 0 {
            warn(a.name, &format!("hook_direct: inject failed: {ret}"));
            return false;
        }
        true
    }

    /// `create_inject_process`
    fn create_inject_process(
        &mut self,
        a: &InitArgs<'_>,
        inject: &std::path::Path,
        hook: &std::path::Path,
        anticheat: bool,
    ) -> bool {
        let inject = std::path::absolute(inject).unwrap_or_else(|_| inject.to_owned());
        let hook = std::path::absolute(hook).unwrap_or_else(|_| hook.to_owned());
        let id = if anticheat { a.thread_id } else { a.process_id };
        let cmd = format!("\"{}\" \"{}\" {} {id}", inject.display(), hook.display(), u32::from(anticheat));
        let mut cmd: Vec<u16> = wide(&cmd);
        let app: Vec<u16> = inject.as_os_str().encode_wide_z();
        // SAFETY : structures locales ; le fil du processus est refermé.
        unsafe {
            let mut si: STARTUPINFOW = std::mem::zeroed();
            si.cb = size_of::<STARTUPINFOW>() as u32;
            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            if CreateProcessW(
                app.as_ptr(),
                cmd.as_mut_ptr(),
                null(),
                null(),
                0,
                CREATE_NO_WINDOW,
                null(),
                null(),
                &si,
                &mut pi,
            ) != 0
            {
                CloseHandle(pi.hThread);
                self.injector_process = pi.hProcess;
                true
            } else {
                warn(a.name, &format!("Failed to create inject helper process: {}", last_error()));
                false
            }
        }
    }

    /// `init_capture_data`
    pub(crate) fn init_capture_data(&mut self, name: &str) -> CaptureResult {
        let Some(i) = self.info() else { return CaptureResult::Fail };
        let (map_id, map_size, hook_window) = (i.map_id, i.map_size, i.window);
        // SAFETY : vue précédente ouverte par ce module.
        unsafe {
            if !self.data.is_null() {
                UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.data as *mut c_void });
                self.data = null_mut();
            }
        }
        close(&mut self.hook_data_map);
        let open = |w: isize| self.names.map(&format!("CaptureHook_Texture_{}_", w as u64), map_id);
        let mut error = 0;
        self.hook_data_map = open(self.window);
        if self.hook_data_map.is_null() {
            error = last_error();
            self.hook_data_map = open(hook_window as isize);
            if !self.hook_data_map.is_null() {
                error = 0;
            }
        }
        if self.hook_data_map.is_null() {
            if error == ERROR_FILE_NOT_FOUND {
                return CaptureResult::Retry;
            }
            warn(name, &format!("init_capture_data: failed to open file mapping: {error}"));
            return CaptureResult::Fail;
        }
        // SAFETY : la taille vient du crochet.
        let view = unsafe { MapViewOfFile(self.hook_data_map, FILE_MAP_ALL_ACCESS, 0, 0, map_size as usize) };
        if view.Value.is_null() {
            warn(name, &format!("init_capture_data: failed to map data view: {}", last_error()));
            return CaptureResult::Fail;
        }
        self.data = view.Value as *mut u8;
        CaptureResult::Success
    }

    /// `init_shmem_capture` / `init_shtex_capture` : taille et espace de
    /// couleur.
    pub(crate) fn init_texture(&mut self, memory: bool, pq: bool) -> Result<(u32, u32, ColorSpace), String> {
        let Some(i) = self.info() else { return Err("init_capture_data: no hook info".into()) };
        let (cx, cy, pitch, fmt) = (i.cx, i.cy, i.pitch, i.format);
        self.pq = pq;
        self.shtex = None;
        self.memory = None;
        let format = if memory {
            let f = Format::from_dxgi(fmt).ok_or_else(|| "init_shmem_capture: failed to create texture".to_owned())?;
            self.memory = Some((f, cx, cy, pitch));
            f
        } else {
            // SAFETY : la vue commence par `struct shtex_data`.
            let handle = unsafe { (self.data as *const u32).read_unaligned() };
            let t = Shtex::open(handle).ok_or_else(|| "init_shtex_capture: failed to open shared handle".to_owned())?;
            let f = t.format;
            self.shtex = Some(t);
            f
        };
        let space = match format {
            Format::Rgba16F | Format::Rgba32F => ColorSpace::Scrgb,
            Format::R10G10B10A2 if pq => ColorSpace::Scrgb,
            _ => ColorSpace::Srgb,
        };
        Ok((cx, cy, space))
    }

    /// `copy_shmem_tex`, ou la texture partagée lue.
    pub(crate) fn copy_texture(&mut self) -> Option<Frame> {
        let flip = self.info().is_some_and(|i| i.flip);
        if let Some(t) = &self.shtex {
            return t.read(flip, self.pq);
        }
        let (format, cx, cy, pitch) = self.memory?;
        if self.data.is_null() {
            return None;
        }
        // SAFETY : en-tête `struct shmem_data` au début de la vue ; les
        // tampons du crochet sont lus sous leur mutex.
        unsafe {
            let shmem = self.data as *const ShmemData;
            let mut cur = std::ptr::read_volatile(&(*shmem).last_tex);
            if !(0..=1).contains(&cur) {
                return None;
            }
            let next = if cur == 1 { 0 } else { 1 };
            let mutex = if signalled(self.texture_mutexes[cur as usize]) {
                self.texture_mutexes[cur as usize]
            } else if signalled(self.texture_mutexes[next as usize]) {
                cur = next;
                self.texture_mutexes[next as usize]
            } else {
                return None;
            };
            let offset = if cur == 0 { (*shmem).tex1_offset } else { (*shmem).tex2_offset };
            let len = pitch as usize * cy as usize;
            let buf = std::slice::from_raw_parts(self.data.add(offset as usize), len);
            let f = convert(buf, pitch as usize, cx, cy, format, flip, self.pq);
            ReleaseMutex(mutex);
            f
        }
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        self.stop();
        close(&mut self.injector_process);
    }
}

trait WideZ {
    fn encode_wide_z(&self) -> Vec<u16>;
}

impl WideZ for std::ffi::OsStr {
    fn encode_wide_z(&self) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        self.encode_wide().chain(Some(0)).collect()
    }
}

// ---------------------------------------------------------------------------
// Fenêtres

/// `ms_get_window_exe`, `_title`, `_class` (`None` sans exécutable).
pub(crate) fn window_info(hwnd: isize) -> Option<WindowInfo> {
    let h = hwnd as HWND;
    let exe = crate::capture::imp::window_exe(h)?;
    Some(WindowInfo { title: crate::capture::imp::window_title(h), class: crate::capture::imp::window_class(h), exe })
}

/// `GetWindowThreadProcessId` : (fil, processus).
pub(crate) fn window_thread_process(hwnd: isize) -> (u32, u32) {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    let mut pid = 0u32;
    // SAFETY : une fenêtre fermée rend zéro.
    let tid = unsafe { GetWindowThreadProcessId(hwnd as HWND, &mut pid) };
    (tid, pid)
}

/// `FindWindowW` sur la classe.
pub(crate) fn find_window_class(class: &str) -> Option<isize> {
    use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW;
    let c = wide(class);
    // SAFETY : nom terminé par un zéro.
    let h = unsafe { FindWindowW(c.as_ptr(), null()) };
    (!h.is_null()).then_some(h as isize)
}

/// Un crochet est déjà dans le processus (`CaptureHook_Restart<pid>`).
pub(crate) fn hook_restart_exists(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    // SAFETY : poignée refermée ici.
    let sid = unsafe {
        let p = OpenProcess(PROCESS_QUERY_INFORMATION, 0, pid);
        if p.is_null() {
            None
        } else {
            let s = if is_app(p) { app_sid(p) } else { None };
            CloseHandle(p);
            s
        }
    };
    let mut h = Names { pid, sid }.event("CaptureHook_Restart");
    let found = !h.is_null();
    close(&mut h);
    found
}

/// `get_fullscreen_window` : `None` sans fenêtre utilisable,
/// `Some(None)` si la fenêtre au premier plan n'est pas en plein écran.
pub(crate) fn fullscreen_foreground() -> Option<Option<isize>> {
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_STYLE, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect, WS_BORDER, WS_MAXIMIZE,
    };
    // SAFETY : structures locales.
    unsafe {
        let window = GetForegroundWindow();
        if window.is_null() {
            return None;
        }
        let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        if GetWindowRect(window, &mut rect) == 0 {
            return None;
        }
        let styles = GetWindowLongPtrW(window, GWL_STYLE) as u32;
        if styles & WS_MAXIMIZE != 0 && styles & WS_BORDER != 0 {
            return None;
        }
        let monitor = MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST);
        if monitor.is_null() {
            return None;
        }
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut mi) == 0 {
            return None;
        }
        let m = mi.rcMonitor;
        let near = |a: i32, b: i32| (a - b).abs() <= 2;
        if near(rect.left, m.left) && near(rect.right, m.right) && near(rect.top, m.top) && near(rect.bottom, m.bottom)
        {
            Some(Some(window as isize))
        } else {
            Some(None)
        }
    }
}

/// `thread_is_suspended` (`NtQuerySystemInformation`).
pub(crate) fn thread_is_suspended(process_id: u32, thread_id: u32) -> bool {
    const SYSTEM_PROCESS_INFORMATION: u32 = 5;
    const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;
    let Some(f) = nt_func("NtQuerySystemInformation") else { return false };
    // SAFETY : signature de `NtQuerySystemInformation`.
    let f: NtQuerySystemInformation =
        unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, NtQuerySystemInformation>(f) };
    let mut size: u32 = 524_288;
    let mut data: Vec<u64>;
    loop {
        data = vec![0u64; size as usize / 8 + 1];
        let mut ret = 0u32;
        // SAFETY : tampon de `size` octets.
        let st = unsafe { f(SYSTEM_PROCESS_INFORMATION, data.as_mut_ptr() as *mut c_void, size, &mut ret) };
        if st >= 0 {
            break;
        }
        if st != STATUS_INFO_LENGTH_MISMATCH {
            return false;
        }
        size += 524_288;
    }
    let bytes = data.len() * 8;
    let base = data.as_ptr() as *const u8;
    let rd32 = |off: usize| -> u32 {
        // SAFETY : lecture bornée par `bytes`.
        if off + 4 <= bytes { unsafe { (base.add(off) as *const u32).read_unaligned() } } else { 0 }
    };
    let rd64 = |off: usize| -> u64 {
        // SAFETY : lecture bornée par `bytes`.
        if off + 8 <= bytes { unsafe { (base.add(off) as *const u64).read_unaligned() } } else { 0 }
    };
    // `OBS_SYSTEM_PROCESS_INFORMATION2` (256 octets en 64 bits), puis les
    // `OBS_SYSTEM_THREAD_INFORMATION` (80 octets).
    let mut off = 0usize;
    loop {
        if rd64(off + 80) == u64::from(process_id) {
            break;
        }
        let next = rd32(off) as usize;
        if next == 0 {
            return false;
        }
        off += next;
    }
    let count = rd32(off + 4) as usize;
    let threads = off + 256;
    for i in 0..count {
        let t = threads + i * 80;
        if rd64(t + 48) == u64::from(thread_id) {
            return rd32(t + 68) == 5 && rd32(t + 72) == 5;
        }
    }
    false
}

// ---------------------------------------------------------------------------
// Jeu d'essai

/// Fenêtre D3D11 d'une couleur unie, présentée en boucle 20 s.
pub(crate) fn test_game(spec: &str, class: &str) {
    use windows::Win32::Foundation::{HMODULE, HWND as WHWND};
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDeviceAndSwapChain, ID3D11Texture2D,
    };
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_DESC, DXGI_SAMPLE_DESC};
    use windows::Win32::Graphics::Dxgi::{
        DXGI_PRESENT, DXGI_SWAP_CHAIN_DESC, DXGI_SWAP_EFFECT_DISCARD, DXGI_USAGE_RENDER_TARGET_OUTPUT,
    };
    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, RegisterClassW,
        SW_SHOWNOACTIVATE, ShowWindow, TranslateMessage, WNDCLASSW, WS_EX_NOACTIVATE, WS_OVERLAPPEDWINDOW,
    };
    let mut parts = spec.split('|');
    let title = parts.next().unwrap_or_default();
    let rgb = u32::from_str_radix(parts.next().unwrap_or("00FF00"), 16).unwrap_or(0x00FF00);
    let color =
        [((rgb >> 16) & 0xFF) as f32 / 255.0, ((rgb >> 8) & 0xFF) as f32 / 255.0, (rgb & 0xFF) as f32 / 255.0, 1.0];
    unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        // SAFETY : traitement par défaut.
        unsafe { DefWindowProcW(h, m, w, l) }
    }
    let class_w = wide(class);
    let title_w = wide(title);
    // SAFETY : fenêtre, périphérique et chaîne d'échange de ce processus.
    unsafe {
        let inst = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: inst,
            lpszClassName: class_w.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE,
            class_w.as_ptr(),
            title_w.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            60,
            60,
            320,
            240,
            null_mut(),
            null_mut(),
            inst,
            null(),
        );
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let desc = DXGI_SWAP_CHAIN_DESC {
            BufferDesc: DXGI_MODE_DESC {
                Width: 0,
                Height: 0,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                ..Default::default()
            },
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 1,
            OutputWindow: WHWND(hwnd),
            Windowed: true.into(),
            SwapEffect: DXGI_SWAP_EFFECT_DISCARD,
            Flags: 0,
        };
        let (mut swap, mut device, mut context) = (None, None, None);
        if D3D11CreateDeviceAndSwapChain(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&desc),
            Some(&mut swap),
            Some(&mut device),
            None,
            Some(&mut context),
        )
        .is_err()
        {
            return;
        }
        let (Some(swap), Some(device), Some(context)) = (swap, device, context) else { return };
        let Ok(back) = swap.GetBuffer::<ID3D11Texture2D>(0) else { return };
        let mut rtv = None;
        if device.CreateRenderTargetView(&back, None, Some(&mut rtv)).is_err() {
            return;
        }
        let Some(rtv) = rtv else { return };
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let mut msg: MSG = std::mem::zeroed();
        while std::time::Instant::now() < end {
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            context.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            context.ClearRenderTargetView(&rtv, &color);
            let _ = swap.Present(1, DXGI_PRESENT(0));
        }
    }
}
