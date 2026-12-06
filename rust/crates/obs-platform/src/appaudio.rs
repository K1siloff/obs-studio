//! Capture audio d'une application (`wasapi_process_output_capture` de
//! `win-wasapi.cpp`) : le son d'un processus et de ses enfants, par la
//! boucle de processus de WASAPI (`AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK`),
//! au format du mixage d'OBS.
//!
//! Comme le C sans file RTWQ : un fil de capture qui attend le signal de
//! WASAPI (10 ms au plus), et des reprises toutes les 3 s tant que la
//! source est active (`ReconnectThread`).

use crate::capture::WindowInfo;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

/// `RECONNECT_INTERVAL`
const RECONNECT_INTERVAL_MS: u64 = 3000;

/// Rappel des paquets : échantillons entrelacés, images, canaux, fréquence.
pub type Callback = Box<dyn FnMut(&[f32], usize, u16, u32) + Send>;

/// `GetSpeakerChannelMask` d'après le nombre de canaux de la sortie
/// (`get_audio_channels` inverse : 1 mono, 2 stéréo, 3 2.1, 4 4.0, 5 4.1,
/// 6 5.1, 8 7.1).
pub fn channel_mask(channels: u16) -> u32 {
    match channels {
        2 => 0x3,
        3 => 0xB,
        4 => 0x107,
        5 => 0x10F,
        6 => 0x60F,
        8 => 0x63F,
        // `return (DWORD)layout` : `SPEAKERS_MONO` vaut 1.
        1 => 1,
        _ => 0,
    }
}

#[derive(Default)]
struct State {
    info: WindowInfo,
    priority: i64,
    /// `initSignal` / `Start()`
    start: bool,
    /// `restartSignal`
    restart: bool,
    /// `exitSignal` (avec `stopSignal`)
    exit: bool,
    /// Source active : le fil de reprise n'existe que dans cet état.
    active: bool,
    hooked: bool,
    hwnd: isize,
}

struct Shared {
    state: Mutex<State>,
    cv: Condvar,
}

fn lock(s: &Shared) -> MutexGuard<'_, State> {
    s.state.lock().unwrap_or_else(|e| e.into_inner())
}

/// Une capture audio d'application en cours.
pub struct ProcessAudio {
    shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl ProcessAudio {
    /// Crée la source et lance sa capture (`WASAPISource` puis `Start`) au
    /// format du mixage (`rate`, `channels`).
    pub fn new(info: WindowInfo, priority: i64, rate: u32, channels: u16, cb: Callback) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(State { info, priority, start: true, ..State::default() }),
            cv: Condvar::new(),
        });
        let s = shared.clone();
        let thread = std::thread::Builder::new()
            .name("win-wasapi: capture thread".into())
            .spawn(move || imp::run(&s, rate, channels, cb))
            .ok();
        Self { shared, thread }
    }

    /// `Update` : relance la capture si la fenêtre ou la priorité change.
    pub fn update(&self, info: WindowInfo, priority: i64) {
        let mut st = lock(&self.shared);
        if st.info != info || st.priority != priority {
            st.info = info;
            st.priority = priority;
            st.restart = true;
            self.shared.cv.notify_all();
        }
    }

    /// `Activate` / `Deactivate` : les reprises après un échec n'ont lieu
    /// que pendant que la source est active.
    pub fn set_active(&self, active: bool) {
        let mut st = lock(&self.shared);
        if st.active != active {
            st.active = active;
            self.shared.cv.notify_all();
        }
    }

    /// `GetHooked` : une fenêtre trouvée et sa capture ouverte.
    pub fn hooked(&self) -> bool {
        lock(&self.shared).hooked
    }
}

impl Drop for ProcessAudio {
    /// `Stop` puis la fin du fil.
    fn drop(&mut self) {
        lock(&self.shared).exit = true;
        self.shared.cv.notify_all();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Issue d'une capture ouverte.
enum Outcome {
    Exit,
    /// Reprise après ce délai (ms).
    Reconnect(u64),
}

/// Partie commune au fil : attente de la reprise (`ReconnectThread`) puis
/// `Start`. `false` pour s'arrêter.
fn wait_reconnect(shared: &Shared, duration_ms: u64) -> bool {
    let mut st = lock(shared);
    // Le fil de reprise n'existe que tant que la source est active.
    while !st.exit && !st.active {
        st = shared.cv.wait(st).unwrap_or_else(|e| e.into_inner());
    }
    if st.exit {
        return false;
    }
    if duration_ms > 0 {
        // Interrompue par l'arrêt ou par la désactivation (qui réveille le
        // fil de reprise, lequel relance quand même la capture).
        let (g, _) = shared
            .cv
            .wait_timeout_while(st, std::time::Duration::from_millis(duration_ms), |s| !s.exit && s.active)
            .unwrap_or_else(|e| e.into_inner());
        st = g;
        if st.exit {
            return false;
        }
    }
    st.start = true;
    true
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Media::Audio::{
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
        AUDCLNT_STREAMFLAGS_LOOPBACK, AUDIOCLIENT_ACTIVATION_PARAMS, AUDIOCLIENT_ACTIVATION_PARAMS_0,
        AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK, AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS, ActivateAudioInterfaceAsync,
        IActivateAudioInterfaceAsyncOperation, IActivateAudioInterfaceCompletionHandler,
        IActivateAudioInterfaceCompletionHandler_Impl, IAudioCaptureClient, IAudioClient,
        PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE, VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, WAVEFORMATEX,
        WAVEFORMATEXTENSIBLE, WAVEFORMATEXTENSIBLE_0,
    };
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::Win32::System::Com::{BLOB, COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
    use windows::Win32::System::Variant::VT_BLOB;
    use windows::core::{GUID, HRESULT, Interface, implement};

    /// `KSDATAFORMAT_SUBTYPE_IEEE_FLOAT`
    const SUBTYPE_IEEE_FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
    const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
    /// `BUFFER_TIME_100NS`
    const BUFFER_TIME_100NS: i64 = 5 * 10_000_000;

    /// `WASAPIActivateAudioInterfaceCompletionHandler`
    #[implement(IActivateAudioInterfaceCompletionHandler)]
    struct Handler(Arc<(Mutex<bool>, Condvar)>);

    impl IActivateAudioInterfaceCompletionHandler_Impl for Handler_Impl {
        fn ActivateCompleted(
            &self,
            _: windows_core::Ref<IActivateAudioInterfaceAsyncOperation>,
        ) -> windows_core::Result<()> {
            *self.0.0.lock().unwrap_or_else(|e| e.into_inner()) = true;
            self.0.1.notify_all();
            Ok(())
        }
    }

    struct Session {
        client: IAudioClient,
        capture: IAudioCaptureClient,
        hwnd: isize,
        channels: u16,
        rate: u32,
        silence: Vec<f32>,
    }

    /// Événement à remise automatique (`receiveSignal`).
    struct Event(windows_sys::Win32::Foundation::HANDLE);

    impl Drop for Event {
        fn drop(&mut self) {
            // SAFETY : poignée créée par `CreateEventW`.
            unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
        }
    }

    /// `InitClient` + `InitCapture` pour la fenêtre trouvée.
    fn initialize(info: &WindowInfo, priority: i64, rate: u32, channels: u16, event: &Event) -> Option<Session> {
        use crate::capture::SearchMode;
        let hwnd = crate::wincap::find_window(SearchMode::IncludeMinimized, priority, info)?;
        let mut pid = 0u32;
        // SAFETY : `pid` local.
        if unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(hwnd as _, &mut pid) } == 0 {
            return None;
        }
        let block_align = channels * 4;
        let wf = WAVEFORMATEXTENSIBLE {
            Format: WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_EXTENSIBLE,
                nChannels: channels,
                nSamplesPerSec: rate,
                nAvgBytesPerSec: rate * u32::from(block_align),
                nBlockAlign: block_align,
                wBitsPerSample: 32,
                cbSize: (size_of::<WAVEFORMATEXTENSIBLE>() - size_of::<WAVEFORMATEX>()) as u16,
            },
            Samples: WAVEFORMATEXTENSIBLE_0 { wValidBitsPerSample: 32 },
            dwChannelMask: channel_mask(channels),
            SubFormat: SUBTYPE_IEEE_FLOAT,
        };
        let params = AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                    TargetProcessId: pid,
                    ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
                },
            },
        };
        // Sans destruction : `PropVariantClear` libérerait le BLOB, qui
        // pointe sur `params` (le C garde une PROPVARIANT brute).
        let mut pv = std::mem::ManuallyDrop::new(PROPVARIANT::default());
        // SAFETY : variante BLOB qui pointe sur `params`, vivant jusqu'à la
        // fin de l'activation ; les appels COM suivent l'ordre du C.
        unsafe {
            let inner = &mut *pv.Anonymous.Anonymous;
            inner.vt = VT_BLOB;
            inner.Anonymous.blob = BLOB {
                cbSize: size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
                pBlobData: &params as *const _ as *mut u8,
            };
            let done = Arc::new((Mutex::new(false), Condvar::new()));
            let handler: IActivateAudioInterfaceCompletionHandler = Handler(done.clone()).into();
            let op = ActivateAudioInterfaceAsync(
                VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
                &IAudioClient::IID,
                Some(&*pv),
                &handler,
            )
            .ok()?;
            // `GetActivateResult` attend la fin de l'activation.
            let g = done.0.lock().unwrap_or_else(|e| e.into_inner());
            let (g, _) = done
                .1
                .wait_timeout_while(g, std::time::Duration::from_secs(10), |d| !*d)
                .unwrap_or_else(|e| e.into_inner());
            if !*g {
                return None;
            }
            drop(g);
            let mut hr = HRESULT(0);
            let mut unknown = None;
            op.GetActivateResult(&mut hr, &mut unknown).ok()?;
            hr.ok().ok()?;
            let client: IAudioClient = unknown?.cast().ok()?;
            client
                .Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_LOOPBACK,
                    BUFFER_TIME_100NS,
                    0,
                    &wf.Format,
                    None,
                )
                .ok()?;
            let capture: IAudioCaptureClient = client.GetService().ok()?;
            client.SetEventHandle(HANDLE(event.0)).ok()?;
            client.Start().ok()?;
            Some(Session { client, capture, hwnd, channels, rate, silence: Vec::new() })
        }
    }

    impl Session {
        /// `ProcessCaptureData` : `false` si la fenêtre a disparu ou que
        /// WASAPI échoue.
        fn process(&mut self, cb: &mut Callback) -> bool {
            loop {
                if !crate::wincap::is_window(self.hwnd) {
                    return false;
                }
                // SAFETY : tampons rendus par WASAPI, relâchés aussitôt
                // après le rappel.
                unsafe {
                    let Ok(size) = self.capture.GetNextPacketSize() else { return false };
                    if size == 0 {
                        return true;
                    }
                    let mut buffer = std::ptr::null_mut();
                    let (mut frames, mut flags) = (0u32, 0u32);
                    if self.capture.GetBuffer(&mut buffer, &mut frames, &mut flags, None, None).is_err() {
                        return false;
                    }
                    let n = frames as usize * usize::from(self.channels);
                    let data: &[f32] = if flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || buffer.is_null() {
                        if self.silence.len() < n {
                            self.silence.resize(n, 0.0);
                        }
                        &self.silence[..n]
                    } else {
                        std::slice::from_raw_parts(buffer.cast::<f32>(), n)
                    };
                    cb(data, frames as usize, self.channels, self.rate);
                    let _ = self.capture.ReleaseBuffer(frames);
                }
            }
        }
    }

    impl Drop for Session {
        fn drop(&mut self) {
            // SAFETY : client démarré par `initialize`.
            unsafe {
                let _ = self.client.Stop();
            }
        }
    }

    /// `CaptureThread`
    pub(super) fn run(shared: &Shared, rate: u32, channels: u16, mut cb: Callback) {
        // SAFETY : COM du fil, rendu à la fin.
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        let mut task = 0u32;
        // SAFETY : chaîne terminée par un zéro ; caractéristiques rendues à
        // la fin.
        let mm = unsafe {
            windows_sys::Win32::System::Threading::AvSetMmThreadCharacteristicsW(
                windows_sys::core::w!("Audio"),
                &mut task,
            )
        };
        // SAFETY : événement sans nom.
        let event = Event(unsafe {
            windows_sys::Win32::System::Threading::CreateEventW(std::ptr::null(), 0, 0, std::ptr::null())
        });
        loop {
            let (info, priority) = {
                let mut st = lock(shared);
                while !st.exit && !st.start {
                    st = shared.cv.wait(st).unwrap_or_else(|e| e.into_inner());
                }
                if st.exit {
                    break;
                }
                st.start = false;
                (st.info.clone(), st.priority)
            };
            let outcome = match initialize(&info, priority, rate, channels, &event) {
                None => Outcome::Reconnect(RECONNECT_INTERVAL_MS),
                Some(mut session) => {
                    {
                        let mut st = lock(shared);
                        st.hooked = true;
                        st.hwnd = session.hwnd;
                    }
                    let outcome = loop {
                        // SAFETY : événement valide ; 10 ms au plus, comme le C
                        // pour une boucle de sortie.
                        unsafe { windows_sys::Win32::System::Threading::WaitForSingleObject(event.0, 10) };
                        {
                            let mut st = lock(shared);
                            if st.exit {
                                break Outcome::Exit;
                            }
                            if st.restart {
                                st.restart = false;
                                break Outcome::Reconnect(0);
                            }
                        }
                        if !session.process(&mut cb) {
                            break Outcome::Reconnect(RECONNECT_INTERVAL_MS);
                        }
                    };
                    drop(session);
                    let mut st = lock(shared);
                    st.hooked = false;
                    st.hwnd = 0;
                    outcome
                }
            };
            match outcome {
                Outcome::Exit => break,
                Outcome::Reconnect(d) => {
                    if !wait_reconnect(shared, d) {
                        break;
                    }
                }
            }
        }
        drop(event);
        if !mm.is_null() {
            // SAFETY : rendu par `AvSetMmThreadCharacteristicsW`.
            unsafe { windows_sys::Win32::System::Threading::AvRevertMmThreadCharacteristics(mm) };
        }
        if com {
            // SAFETY : `CoInitializeEx` réussi plus haut.
            unsafe { CoUninitialize() };
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;

    pub(super) fn run(shared: &Shared, _: u32, _: u16, _: Callback) {
        let mut st = lock(shared);
        while !st.exit {
            st = shared.cv.wait(st).unwrap_or_else(|e| e.into_inner());
        }
    }
}

/// Son d'essai joué par un processus enfant des tests (sinusoïde très
/// faible sur la sortie par défaut).
#[doc(hidden)]
pub mod test_tone {
    /// Joue `freq` Hz à l'amplitude `amp` pendant `secs` secondes ; `false`
    /// sans sortie audio.
    #[cfg(windows)]
    pub fn play(freq: f32, amp: f32, secs: f32) -> bool {
        use windows::Win32::Media::Audio::{
            AUDCLNT_SHAREMODE_SHARED, IAudioClient, IAudioRenderClient, IMMDeviceEnumerator, MMDeviceEnumerator,
            eConsole, eRender,
        };
        use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
        // SAFETY : COM du fil ; tampons de WASAPI écrits dans leurs bornes.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let Ok(en) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else {
                return false;
            };
            let Ok(dev) = en.GetDefaultAudioEndpoint(eRender, eConsole) else { return false };
            let Ok(client) = dev.Activate::<IAudioClient>(CLSCTX_ALL, None) else { return false };
            let Ok(fmt) = client.GetMixFormat() else { return false };
            let (ch, rate) = (usize::from((*fmt).nChannels), (*fmt).nSamplesPerSec);
            // Le format partagé est en flottant 32 bits.
            if (*fmt).wBitsPerSample != 32 {
                return false;
            }
            if client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 1_000_000, 0, fmt, None).is_err() {
                return false;
            }
            let Ok(render) = client.GetService::<IAudioRenderClient>() else { return false };
            let Ok(size) = client.GetBufferSize() else { return false };
            if client.Start().is_err() {
                return false;
            }
            let end = std::time::Instant::now() + std::time::Duration::from_secs_f32(secs);
            let mut n = 0u64;
            while std::time::Instant::now() < end {
                let pad = client.GetCurrentPadding().unwrap_or(size);
                let avail = size - pad;
                if avail > 0
                    && let Ok(p) = render.GetBuffer(avail)
                {
                    let out = std::slice::from_raw_parts_mut(p.cast::<f32>(), avail as usize * ch);
                    for f in out.chunks_exact_mut(ch) {
                        let v = amp * (std::f32::consts::TAU * freq * (n as f32 / rate as f32)).sin();
                        f.fill(v);
                        n += 1;
                    }
                    let _ = render.ReleaseBuffer(avail, 0);
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            let _ = client.Stop();
            true
        }
    }

    #[cfg(not(windows))]
    pub fn play(_: f32, _: f32, _: f32) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masques_des_canaux() {
        assert_eq!([1, 2, 3, 4, 5, 6, 8].map(channel_mask), [1, 0x3, 0xB, 0x107, 0x10F, 0x60F, 0x63F]);
    }

    /// Fenêtre absente : rien d'accroché, la source se ferme sans attendre.
    #[test]
    fn fenetre_absente() {
        let info = WindowInfo { title: "aucune".into(), class: "ClasseAbsente".into(), exe: "absent.exe".into() };
        let p = ProcessAudio::new(info, 0, 48000, 2, Box::new(|_, _, _, _| {}));
        p.set_active(true);
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(!p.hooked());
        let t = std::time::Instant::now();
        drop(p);
        assert!(t.elapsed().as_secs() < 2, "fermeture pendant l'attente de reprise");
    }

    /// Vrai son d'un autre processus (sinusoïde de 440 Hz à −66 dB) : la
    /// source trouve sa fenêtre, s'accroche et reçoit ce son, au format
    /// demandé.
    #[cfg(windows)]
    #[test]
    fn son_d_une_vraie_application() {
        use crate::wincap::test_window;
        if std::env::var(test_window::ENV).is_ok() {
            return;
        }
        let title = format!("obs-rs essai son {}", std::process::id());
        let Ok(mut child) =
            test_window::spawn_with_tone("wincap::tests::fenetre_d_essai_enfant", &title, 0x203040, 440)
        else {
            eprintln!("processus enfant impossible : test sauté");
            return;
        };
        let exe = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().into_owned();
        let info = WindowInfo { title, class: test_window::CLASS.into(), exe };
        let got: Arc<Mutex<(Vec<f32>, u16, u32)>> = Arc::default();
        let g = got.clone();
        // Fenêtre pas encore ouverte : la première tentative échoue, la
        // reprise 3 s plus tard (source active) la trouve.
        let p = ProcessAudio::new(
            info,
            0,
            48000,
            2,
            Box::new(move |data, frames, ch, rate| {
                let mut g = g.lock().unwrap();
                g.0.extend(data.chunks_exact(usize::from(ch)).take(frames).map(|f| f[0]));
                (g.1, g.2) = (ch, rate);
            }),
        );
        p.set_active(true);
        let t0 = std::time::Instant::now();
        let mut ok = false;
        while t0.elapsed().as_secs() < 12 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            if got.lock().unwrap().0.iter().filter(|v| v.abs() > 1e-6).count() > 9600 {
                ok = true;
                break;
            }
        }
        let hooked = p.hooked();
        drop(p);
        let _ = child.kill();
        let g = got.lock().unwrap();
        if !ok && g.0.is_empty() && !hooked {
            eprintln!("pas de sortie audio ou boucle de processus refusée : test sauté");
            return;
        }
        assert!(ok, "son de l'application reçu");
        assert!(hooked);
        assert_eq!((g.1, g.2), (2, 48000));
        // Fréquence par passages à zéro sur la partie non silencieuse.
        let s: Vec<f32> = g.0.iter().copied().skip_while(|v| v.abs() <= 1e-6).collect();
        let s = &s[..s.len().min(48000)];
        let crossings = s.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count();
        let freq = crossings as f32 / 2.0 / (s.len() as f32 / 48000.0);
        assert!((freq - 440.0).abs() < 15.0, "fréquence reçue {freq}");
        let peak = s.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!((peak - 0.0005).abs() < 0.0002, "amplitude reçue {peak}");
    }
}
