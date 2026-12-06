//! Reconnaissance vocale des sous-titres (`captions-mssapi.cpp`,
//! `captions-mssapi-stream.cpp` de `frontend-tools`) : le reconnaisseur de
//! Microsoft Speech API (SAPI 5), en dictée, écoute un flux audio COM
//! (`CaptionStream`, un `ISpAudio`) que l'application remplit avec le son
//! d'une source, en mono 16 bits ; chaque phrase reconnue est rendue en
//! UTF-8.
//!
//! Seul Windows est pris en charge, comme dans OBS.

/// Langue proposée (`locale_info`) : identifiant (`LANGID`), nom anglais
/// (`LOCALE_SENGLISHLANGUAGENAME`), et si c'est la langue du système.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Locale {
    pub id: u16,
    pub name: String,
    pub system: bool,
}

/// Langues d'`get_valid_locale_names` (hors langue du système).
const DEFAULT_LOCALES: [u16; 26] = [
    0x0409, 0x0401, 0x0402, 0x0403, 0x0404, 0x0405, 0x0406, 0x0407, 0x0408, 0x040a, 0x040b, 0x040c, 0x040d, 0x040e,
    0x040f, 0x0410, 0x0411, 0x0412, 0x0413, 0x0414, 0x0415, 0x0416, 0x0417, 0x0418, 0x0419, 0x041a,
];

/// `GetUserDefaultUILanguage`.
pub fn user_default_ui_language() -> u16 {
    #[cfg(windows)]
    {
        // SAFETY : fonction sans argument.
        unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() }
    }
    #[cfg(not(windows))]
    {
        0x0409
    }
}

/// `get_valid_locale_names` : la langue du système d'abord, puis les
/// langues connues ; seules celles qu'un reconnaisseur installé comprend.
pub fn valid_locales() -> Vec<Locale> {
    #[cfg(windows)]
    {
        imp::with_com(|| {
            let def = user_default_ui_language();
            let mut out = Vec::new();
            if imp::valid_lang(def)
                && let Some(name) = imp::locale_name(def)
            {
                out.push(Locale { id: def, name, system: true });
            }
            for id in DEFAULT_LOCALES {
                if id != def
                    && imp::valid_lang(id)
                    && let Some(name) = imp::locale_name(id)
                {
                    out.push(Locale { id, name, system: false });
                }
            }
            out
        })
    }
    #[cfg(not(windows))]
    {
        let _ = DEFAULT_LOCALES;
        Vec::new()
    }
}

/// `valid_lang` : un reconnaisseur de cette langue est installé.
pub fn valid_lang(id: u16) -> bool {
    #[cfg(windows)]
    {
        imp::with_com(|| imp::valid_lang(id))
    }
    #[cfg(not(windows))]
    {
        let _ = id;
        false
    }
}

/// Phrase reconnue.
pub type OnText = Box<dyn Fn(String) + Send>;

/// Reconnaissance en cours (`mssapi_captions`) ; arrêtée à la
/// destruction.
pub struct Recognizer {
    #[cfg(windows)]
    inner: imp::Handle,
}

impl Recognizer {
    /// Démarre la dictée dans la langue `lang` (`LANGID`).
    pub fn start(lang: u16, on_text: OnText) -> Result<Self, String> {
        #[cfg(windows)]
        {
            imp::Handle::start(lang, on_text).map(|inner| Self { inner })
        }
        #[cfg(not(windows))]
        {
            let _ = (lang, on_text);
            Err("reconnaissance vocale disponible sous Windows seulement".into())
        }
    }

    /// Fréquence attendue par le reconnaisseur (`SetFormat`), 16 kHz au
    /// départ.
    pub fn sample_rate(&self) -> u32 {
        #[cfg(windows)]
        {
            self.inner.sample_rate()
        }
        #[cfg(not(windows))]
        {
            16_000
        }
    }

    /// `pcm_data` : échantillons mono 16 bits, ignorés tant que la dictée
    /// n'a pas commencé.
    pub fn push(&self, samples: &[i16]) {
        #[cfg(windows)]
        self.inner.push(samples);
        #[cfg(not(windows))]
        let _ = samples;
    }
}

/// Conversion flottant → 16 bits de swresample (`lrintf(x * 32768)`
/// borné).
pub fn to_s16(v: f32) -> i16 {
    (v * 32768.0).round_ties_even().clamp(-32768.0, 32767.0) as i16
}

#[cfg(windows)]
mod imp {
    use super::OnText;
    use std::collections::VecDeque;
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::{Arc, Condvar, Mutex, MutexGuard};
    use std::thread::JoinHandle;
    use windows::Win32::Foundation::{E_INVALIDARG, E_NOTIMPL, E_POINTER, HANDLE, S_FALSE, S_OK};
    use windows::Win32::Media::Audio::WAVEFORMATEX;
    use windows::Win32::Media::Speech::{
        IEnumSpObjectTokens, ISpAudio, ISpAudio_Impl, ISpObjectToken, ISpObjectTokenCategory, ISpRecoContext,
        ISpRecoGrammar, ISpRecoResult, ISpRecognizer, ISpStreamFormat_Impl, SPAUDIOBUFFERINFO, SPAUDIOSTATE,
        SPAUDIOSTATUS, SPCAT_RECOGNIZERS, SPEI_END_SR_STREAM, SPEI_RECOGNITION, SPEI_RESERVED1, SPEI_RESERVED2,
        SPET_LPARAM_IS_OBJECT, SPET_LPARAM_IS_POINTER, SPET_LPARAM_IS_STRING, SPET_LPARAM_IS_TOKEN, SPEVENT,
        SPLO_STATIC, SPRS_ACTIVE, SPRST_ACTIVE, SPRST_INACTIVE, SpInprocRecognizer, SpObjectTokenCategory,
    };
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemAlloc, CoTaskMemFree,
        CoUninitialize, ISequentialStream_Impl, IStream, IStream_Impl, LOCKTYPE, STATFLAG, STATFLAG_DEFAULT, STATSTG,
        STGC, STGTY_STREAM, STREAM_SEEK, STREAM_SEEK_CUR,
    };
    use windows::core::{GUID, HRESULT, IUnknown, Interface, PCWSTR, PWSTR, implement};

    /// `SPDFID_WaveFormatEx`.
    const SPDFID_WAVEFORMATEX: GUID = GUID::from_u128(0xc31adbae_527f_4ff5_a230_f62bb61ff70c);
    const STG_E_INVALIDFUNCTION: HRESULT = HRESULT(0x8003_0001_u32 as i32);
    const STG_E_INVALIDPOINTER: HRESULT = HRESULT(0x8003_0009_u32 as i32);
    const WAVE_FORMAT_PCM: u16 = 1;

    /// COM ouvert sur ce fil le temps de `f`.
    pub(super) fn with_com<T>(f: impl FnOnce() -> T) -> T {
        // SAFETY : appariée avec `CoUninitialize` quand elle réussit.
        let ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        let r = f();
        if ok {
            // SAFETY : `CoInitializeEx` a réussi sur ce fil.
            unsafe { CoUninitialize() };
        }
        r
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    /// `SpFindBestToken(SPCAT_RECOGNIZERS, "language=%x")`.
    fn find_token(id: u16) -> windows::core::Result<ISpObjectToken> {
        let req = wide(&format!("language={id:x}"));
        // SAFETY : appels COM sur des objets valides, chaînes terminées par
        // un zéro qui vivent pendant l'appel.
        unsafe {
            let cat: ISpObjectTokenCategory = CoCreateInstance(&SpObjectTokenCategory, None, CLSCTX_ALL)?;
            cat.SetId(SPCAT_RECOGNIZERS, false)?;
            let list: IEnumSpObjectTokens = cat.EnumTokens(PCWSTR(req.as_ptr()), PCWSTR::null())?;
            let mut token: Option<ISpObjectToken> = None;
            let mut fetched = 0u32;
            list.Next(1, &mut token, Some(&mut fetched))?;
            token.ok_or_else(|| windows::core::Error::from(HRESULT(0x8004_5039_u32 as i32)))
        }
    }

    pub(super) fn valid_lang(id: u16) -> bool {
        find_token(id).is_ok()
    }

    /// `get_locale_name` : nom anglais de la langue.
    pub(super) fn locale_name(id: u16) -> Option<String> {
        let mut buf = [0u16; 256];
        // SAFETY : tampon local de 256 caractères.
        let n =
            unsafe { windows_sys::Win32::Globalization::GetLocaleInfoW(u32::from(id), 0x1001, buf.as_mut_ptr(), 256) };
        (n > 0).then(|| String::from_utf16_lossy(&buf[..(n as usize).saturating_sub(1)]))
    }

    /// `LCIDToLocaleName` puis `LocaleNameToLCID`, comme le passage par le
    /// nom de langue entre `obs_captions::start` et `mssapi_captions`.
    fn round_trip(id: u16) -> Option<u32> {
        use windows_sys::Win32::Globalization::{LCIDToLocaleName, LocaleNameToLCID};
        let mut name = [0u16; 256];
        // SAFETY : tampon local de 256 caractères.
        if unsafe { LCIDToLocaleName(u32::from(id), name.as_mut_ptr(), 256, 0) } == 0 {
            log::warn!("[Captions] Failed to get locale name");
            return None;
        }
        // SAFETY : `name` est terminé par un zéro.
        Some(unsafe { LocaleNameToLCID(name.as_ptr(), 0) })
    }

    /// Tampon partagé entre l'application et SAPI (`CaptionStream`).
    struct Buf {
        data: VecDeque<u8>,
        pos: u64,
        write_pos: u64,
        state: SPAUDIOSTATE,
        format: WAVEFORMATEX,
        buf_info: SPAUDIOBUFFERINFO,
        vol: u32,
        notify_size: u32,
        stopped: bool,
    }

    struct Shared {
        m: Mutex<Buf>,
        cv: Condvar,
        /// `started` : la dictée a commencé.
        started: AtomicBool,
        /// Fréquence du format choisi par SAPI.
        rate: AtomicU32,
    }

    impl Shared {
        fn lock(&self) -> MutexGuard<'_, Buf> {
            self.m.lock().unwrap_or_else(|e| e.into_inner())
        }

        /// `CaptionStream::Stop`.
        fn stop(&self) {
            {
                let mut b = self.lock();
                b.data.clear();
                b.stopped = true;
            }
            self.cv.notify_all();
        }
    }

    /// `CaptionStream`.
    #[implement(ISpAudio)]
    struct CaptionStream {
        s: Arc<Shared>,
        event: HANDLE,
    }

    impl Drop for CaptionStream {
        fn drop(&mut self) {
            // SAFETY : poignée créée par `CreateEventW`.
            unsafe { windows_sys::Win32::Foundation::CloseHandle(self.event.0) };
        }
    }

    impl ISequentialStream_Impl for CaptionStream_Impl {
        fn Read(&self, pv: *mut c_void, cb: u32, pcbread: *mut u32) -> HRESULT {
            if pv.is_null() {
                return STG_E_INVALIDPOINTER;
            }
            let want = cb as usize;
            let mut b = self
                .s
                .cv
                .wait_while(self.s.lock(), |b| b.data.len() < want && !b.stopped)
                .unwrap_or_else(|e| e.into_inner());
            let (n, hr) = if want > b.data.len() { (b.data.len(), S_FALSE) } else { (want, S_OK) };
            let (a, c) = b.data.as_slices();
            let first = n.min(a.len());
            // SAFETY : SAPI fournit `cb` octets à `pv` ; `n <= cb`.
            unsafe {
                std::ptr::copy_nonoverlapping(a.as_ptr(), pv.cast::<u8>(), first);
                std::ptr::copy_nonoverlapping(c.as_ptr(), pv.cast::<u8>().add(first), n - first);
            }
            b.data.drain(..n);
            b.pos += n as u64;
            if !pcbread.is_null() {
                // SAFETY : pointeur de sortie fourni par l'appelant.
                unsafe { *pcbread = n as u32 };
            }
            hr
        }

        fn Write(&self, _: *const c_void, _: u32, _: *mut u32) -> HRESULT {
            STG_E_INVALIDFUNCTION
        }
    }

    impl IStream_Impl for CaptionStream_Impl {
        fn Seek(&self, mv: i64, origin: STREAM_SEEK, newpos: *mut u64) -> windows::core::Result<()> {
            if newpos.is_null() {
                return Err(E_POINTER.into());
            }
            if origin != STREAM_SEEK_CUR || mv != 0 {
                return Err(E_NOTIMPL.into());
            }
            // SAFETY : pointeur de sortie vérifié.
            unsafe { *newpos = self.s.lock().pos };
            Ok(())
        }

        fn SetSize(&self, _: u64) -> windows::core::Result<()> {
            Err(STG_E_INVALIDFUNCTION.into())
        }

        fn CopyTo(
            &self,
            stream: windows::core::Ref<IStream>,
            cb: u64,
            read: *mut u64,
            written: *mut u64,
        ) -> windows::core::Result<()> {
            let Some(stream) = stream.as_ref() else { return Err(STG_E_INVALIDPOINTER.into()) };
            let b = self.s.lock();
            let n = (cb as usize).min(b.data.len());
            let tmp: Vec<u8> = b.data.iter().take(n).copied().collect();
            let mut w = 0u32;
            // SAFETY : tampon local de `n` octets.
            let hr = unsafe { stream.Write(tmp.as_ptr().cast(), n as u32, Some(&mut w)) };
            // SAFETY : pointeurs de sortie facultatifs de l'appelant.
            unsafe {
                if !read.is_null() {
                    *read = n as u64;
                }
                if !written.is_null() {
                    *written = u64::from(w);
                }
            }
            hr.ok()
        }

        fn Commit(&self, _: &STGC) -> windows::core::Result<()> {
            Ok(())
        }

        fn Revert(&self) -> windows::core::Result<()> {
            Ok(())
        }

        fn LockRegion(&self, _: u64, _: u64, _: &LOCKTYPE) -> windows::core::Result<()> {
            Err(STG_E_INVALIDFUNCTION.into())
        }

        fn UnlockRegion(&self, _: u64, _: u64, _: u32) -> windows::core::Result<()> {
            Err(STG_E_INVALIDFUNCTION.into())
        }

        fn Stat(&self, stg: *mut STATSTG, flag: &STATFLAG) -> windows::core::Result<()> {
            if stg.is_null() {
                return Err(E_POINTER.into());
            }
            let size = self.s.lock().data.len() as u64;
            let mut st = STATSTG { r#type: STGTY_STREAM.0 as u32, cbSize: size, ..Default::default() };
            if *flag == STATFLAG_DEFAULT {
                let name = wide("Caption stream");
                // SAFETY : allocation COM de la taille du nom, rendue à
                // l'appelant qui la libère.
                unsafe {
                    let p = CoTaskMemAlloc(name.len() * 2).cast::<u16>();
                    if !p.is_null() {
                        std::ptr::copy_nonoverlapping(name.as_ptr(), p, name.len());
                    }
                    st.pwcsName = PWSTR(p);
                }
            }
            // SAFETY : pointeur de sortie vérifié.
            unsafe { *stg = st };
            Ok(())
        }

        fn Clone(&self) -> windows::core::Result<IStream> {
            Err(E_NOTIMPL.into())
        }
    }

    /// Copie COM d'un `WAVEFORMATEX`.
    fn co_format(f: &WAVEFORMATEX) -> *mut WAVEFORMATEX {
        // SAFETY : allocation COM d'un `WAVEFORMATEX`, rendue à l'appelant.
        unsafe {
            let p = CoTaskMemAlloc(size_of::<WAVEFORMATEX>()).cast::<WAVEFORMATEX>();
            if !p.is_null() {
                p.write_unaligned(*f);
            }
            p
        }
    }

    impl ISpStreamFormat_Impl for CaptionStream_Impl {
        fn GetFormat(&self, guid: *const GUID) -> windows::core::Result<*mut WAVEFORMATEX> {
            if guid.is_null() {
                return Err(E_POINTER.into());
            }
            let f = self.s.lock().format;
            if f.wFormatTag == 0 {
                return Ok(std::ptr::null_mut());
            }
            // SAFETY : SAPI passe un GUID de sortie (déclaré constant par
            // les métadonnées).
            unsafe { *guid.cast_mut() = SPDFID_WAVEFORMATEX };
            Ok(co_format(&f))
        }
    }

    impl ISpAudio_Impl for CaptionStream_Impl {
        fn SetState(&self, state: SPAUDIOSTATE, _: u64) -> windows::core::Result<()> {
            self.s.lock().state = state;
            Ok(())
        }

        fn SetFormat(&self, guid: *const GUID, wfex: *const WAVEFORMATEX) -> windows::core::Result<()> {
            if wfex.is_null() {
                return Err(E_INVALIDARG.into());
            }
            // SAFETY : pointeurs fournis par SAPI.
            if !guid.is_null() && unsafe { *guid } == SPDFID_WAVEFORMATEX {
                // SAFETY : idem.
                let f = unsafe { wfex.read_unaligned() };
                let mut b = self.s.lock();
                b.format = f;
                // `reset_resampler(AUDIO_FORMAT_16BIT, nSamplesPerSec)`.
                self.s.rate.store(f.nSamplesPerSec, Ordering::Release);
                let reserve = (f.nSamplesPerSec / 20) as usize * usize::from(f.nBlockAlign);
                b.data.reserve(reserve);
            }
            Ok(())
        }

        fn GetStatus(&self, status: *mut SPAUDIOSTATUS) -> windows::core::Result<()> {
            if status.is_null() {
                return Err(E_POINTER.into());
            }
            let b = self.s.lock();
            let st = SPAUDIOSTATUS {
                cbNonBlockingIO: b.data.len() as u32,
                State: b.state,
                CurSeekPos: b.pos,
                CurDevicePos: b.write_pos,
                ..Default::default()
            };
            // SAFETY : pointeur de sortie vérifié.
            unsafe { *status = st };
            Ok(())
        }

        fn SetBufferInfo(&self, info: *const SPAUDIOBUFFERINFO) -> windows::core::Result<()> {
            if !info.is_null() {
                // SAFETY : pointeur fourni par SAPI.
                self.s.lock().buf_info = unsafe { *info };
            }
            Ok(())
        }

        fn GetBufferInfo(&self, info: *mut SPAUDIOBUFFERINFO) -> windows::core::Result<()> {
            if info.is_null() {
                return Err(E_POINTER.into());
            }
            // SAFETY : pointeur de sortie vérifié.
            unsafe { *info = self.s.lock().buf_info };
            Ok(())
        }

        fn GetDefaultFormat(&self, id: *mut GUID, wfex: *mut *mut WAVEFORMATEX) -> windows::core::Result<()> {
            if id.is_null() || wfex.is_null() {
                return Err(E_POINTER.into());
            }
            let f = self.s.lock().format;
            // SAFETY : pointeurs de sortie vérifiés.
            unsafe {
                *id = SPDFID_WAVEFORMATEX;
                *wfex = co_format(&f);
            }
            Ok(())
        }

        fn EventHandle(&self) -> HANDLE {
            self.event
        }

        fn GetVolumeLevel(&self, level: *mut u32) -> windows::core::Result<()> {
            if level.is_null() {
                return Err(E_POINTER.into());
            }
            // SAFETY : pointeur de sortie vérifié.
            unsafe { *level = self.s.lock().vol };
            Ok(())
        }

        fn SetVolumeLevel(&self, level: u32) -> windows::core::Result<()> {
            self.s.lock().vol = level;
            Ok(())
        }

        fn GetBufferNotifySize(&self, size: *mut u32) -> windows::core::Result<()> {
            if size.is_null() {
                return Err(E_POINTER.into());
            }
            // SAFETY : pointeur de sortie vérifié.
            unsafe { *size = self.s.lock().notify_size };
            Ok(())
        }

        fn SetBufferNotifySize(&self, size: u32) -> windows::core::Result<()> {
            self.s.lock().notify_size = size;
            Ok(())
        }
    }

    /// `SPFEI`.
    fn spfei(e: i32) -> u64 {
        (1u64 << e) | (1u64 << SPEI_RESERVED1.0) | (1u64 << SPEI_RESERVED2.0)
    }

    /// `SpClearEvent` : libère ce que porte l'événement.
    fn clear_event(ev: &SPEVENT) {
        let kind = (ev._bitfield >> 16) & 0xFFFF;
        let lp = ev.lParam.0 as *mut c_void;
        if lp.is_null() {
            return;
        }
        if kind == SPET_LPARAM_IS_OBJECT.0 || kind == SPET_LPARAM_IS_TOKEN.0 {
            // SAFETY : l'événement possède une référence sur l'objet.
            drop(unsafe { IUnknown::from_raw(lp) });
        } else if kind == SPET_LPARAM_IS_POINTER.0 || kind == SPET_LPARAM_IS_STRING.0 {
            // SAFETY : mémoire COM confiée avec l'événement.
            unsafe { CoTaskMemFree(Some(lp)) };
        }
    }

    /// Objets du reconnaisseur, créés et détruits sur son fil.
    struct Session {
        context: ISpRecoContext,
        grammar: ISpRecoGrammar,
        recognizer: ISpRecognizer,
        notify: HANDLE,
    }

    /// Constructeur de `mssapi_captions`.
    fn open(lang: u16, stream: &ISpAudio) -> windows::core::Result<Session> {
        let lcid = round_trip(lang).ok_or_else(|| windows::core::Error::from(E_INVALIDARG))?;
        let token = find_token(lcid as u16)?;
        // SAFETY : appels COM sur des objets valides.
        unsafe {
            let recognizer: ISpRecognizer = CoCreateInstance(&SpInprocRecognizer, None, CLSCTX_ALL)?;
            recognizer.SetRecognizer(&token)?;
            recognizer.SetRecoState(SPRST_INACTIVE)?;
            let context = recognizer.CreateRecoContext()?;
            let interest = spfei(SPEI_RECOGNITION.0) | spfei(SPEI_END_SR_STREAM.0);
            context.SetInterest(interest, interest)?;
            context.SetNotifyWin32Event()?;
            let notify = context.GetNotifyEventHandle();
            if notify.is_invalid() {
                return Err(windows::Win32::Foundation::E_NOINTERFACE.into());
            }
            recognizer.SetInput(stream, false)?;
            let grammar = context.CreateGrammar(1)?;
            grammar.LoadDictation(PCWSTR::null(), SPLO_STATIC)?;
            Ok(Session { context, grammar, recognizer, notify })
        }
    }

    /// `mssapi_captions::main_thread`.
    fn main_thread(s: &Session, shared: &Shared, stop: HANDLE, on_text: &OnText) -> windows::core::Result<()> {
        use windows_sys::Win32::System::Threading::{INFINITE, WaitForMultipleObjects};
        // SAFETY : appels COM sur des objets valides.
        unsafe {
            s.grammar.SetDictationState(SPRS_ACTIVE)?;
            s.recognizer.SetRecoState(SPRST_ACTIVE)?;
        }
        shared.started.store(true, Ordering::Release);
        let events = [s.notify.0, stop.0];
        loop {
            // SAFETY : deux poignées valides.
            let r = unsafe { WaitForMultipleObjects(2, events.as_ptr(), 0, INFINITE) };
            if r != 0 {
                break;
            }
            let mut exit = false;
            loop {
                let mut ev = SPEVENT::default();
                let mut fetched = 0u32;
                // SAFETY : un événement local.
                if unsafe { s.context.GetEvents(1, &mut ev, &mut fetched) }.is_err() || fetched == 0 {
                    break;
                }
                let id = ev._bitfield & 0xFFFF;
                if id == SPEI_RECOGNITION.0 {
                    let lp = ev.lParam.0 as *mut c_void;
                    if !lp.is_null() {
                        // SAFETY : `lParam` porte un `ISpRecoResult` dont
                        // l'événement possède la référence.
                        let result = unsafe { ISpRecoResult::from_raw(lp) };
                        let mut text = PWSTR::null();
                        // SAFETY : sortie allouée par SAPI, libérée ici.
                        let ok = unsafe { result.GetText(u32::MAX, u32::MAX, true, &mut text, None) }.is_ok();
                        if ok && !text.is_null() {
                            // SAFETY : chaîne terminée par un zéro.
                            let s = String::from_utf16_lossy(unsafe { text.as_wide() });
                            // SAFETY : mémoire COM rendue par `GetText`.
                            unsafe { CoTaskMemFree(Some(text.0.cast())) };
                            // `os_wcs_to_utf8(text, 0, text_utf8, 512)` : rien
                            // si la phrase ne tient pas.
                            let s = if s.len() > 511 { String::new() } else { s };
                            log::debug!("[Captions] \"{s}\"");
                            on_text(s);
                        }
                    }
                } else {
                    clear_event(&ev);
                    if id == SPEI_END_SR_STREAM.0 {
                        exit = true;
                        break;
                    }
                }
            }
            if exit {
                break;
            }
        }
        Ok(())
    }

    /// Événement Windows à remise automatique.
    fn event() -> HANDLE {
        // SAFETY : création sans nom ni attributs.
        HANDLE(unsafe { windows_sys::Win32::System::Threading::CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) })
    }

    pub(super) struct Handle {
        shared: Arc<Shared>,
        stop: HANDLE,
        thread: Option<JoinHandle<()>>,
    }

    // SAFETY : la poignée d'événement s'utilise depuis n'importe quel fil.
    unsafe impl Send for Handle {}
    // SAFETY : idem ; le reste est protégé par des verrous.
    unsafe impl Sync for Handle {}

    struct SendHandle(HANDLE);
    // SAFETY : poignée d'événement Windows.
    unsafe impl Send for SendHandle {}

    impl Handle {
        pub(super) fn start(lang: u16, on_text: OnText) -> Result<Self, String> {
            let format = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_PCM,
                nChannels: 1,
                nSamplesPerSec: 16_000,
                nAvgBytesPerSec: 16_000 * 2,
                nBlockAlign: 2,
                wBitsPerSample: 16,
                cbSize: size_of::<WAVEFORMATEX>() as u16,
            };
            let shared = Arc::new(Shared {
                m: Mutex::new(Buf {
                    data: VecDeque::new(),
                    pos: 0,
                    write_pos: 0,
                    state: SPAUDIOSTATE::default(),
                    format,
                    buf_info: SPAUDIOBUFFERINFO { ulMsMinNotification: 50, ulMsBufferSize: 500, ulMsEventBias: 0 },
                    vol: 0,
                    notify_size: 0,
                    stopped: false,
                }),
                cv: Condvar::new(),
                started: AtomicBool::new(false),
                rate: AtomicU32::new(16_000),
            });
            let stop = event();
            if stop.is_invalid() || stop.0.is_null() {
                return Err("Failed to create event".into());
            }
            let (tx, rx) = std::sync::mpsc::channel::<Result<(), String>>();
            let sh = shared.clone();
            let st = SendHandle(stop);
            let thread = std::thread::Builder::new()
                .name("obs-rs sous-titres".into())
                .spawn(move || {
                    let st = st;
                    with_com(|| {
                        let stream: ISpAudio = CaptionStream { s: sh.clone(), event: event() }.into();
                        let session = match open(lang, &stream) {
                            Ok(s) => s,
                            Err(e) => {
                                log::warn!("[Captions] mssapi_captions: {} ({:X})", e.message(), e.code().0);
                                let _ = tx.send(Err(e.message()));
                                return;
                            }
                        };
                        let _ = tx.send(Ok(()));
                        if let Err(e) = main_thread(&session, &sh, st.0, &on_text) {
                            log::warn!("[Captions] main_thread failed: {} ({:X})", e.message(), e.code().0);
                        }
                        sh.stop();
                        drop(session);
                        drop(stream);
                    });
                })
                .map_err(|_| "Failed to create thread".to_owned())?;
            match rx.recv() {
                Ok(Ok(())) => Ok(Self { shared, stop, thread: Some(thread) }),
                Ok(Err(e)) => {
                    let _ = thread.join();
                    // SAFETY : poignée créée plus haut.
                    unsafe { windows_sys::Win32::Foundation::CloseHandle(stop.0) };
                    Err(e)
                }
                Err(_) => {
                    let _ = thread.join();
                    // SAFETY : idem.
                    unsafe { windows_sys::Win32::Foundation::CloseHandle(stop.0) };
                    Err("Failed to create thread".into())
                }
            }
        }

        pub(super) fn sample_rate(&self) -> u32 {
            self.shared.rate.load(Ordering::Acquire)
        }

        /// `CaptionStream::PushAudio`.
        pub(super) fn push(&self, samples: &[i16]) {
            if !self.shared.started.load(Ordering::Acquire) {
                return;
            }
            let ready = {
                let mut b = self.shared.lock();
                if b.stopped {
                    return;
                }
                b.data.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
                b.write_pos += samples.len() as u64 * 2;
                true
            };
            if ready {
                self.shared.cv.notify_all();
            }
        }
    }

    impl Drop for Handle {
        fn drop(&mut self) {
            if let Some(t) = self.thread.take() {
                // SAFETY : poignée valide jusqu'à sa fermeture ci-dessous.
                unsafe { windows_sys::Win32::System::Threading::SetEvent(self.stop.0) };
                let _ = t.join();
            }
            // SAFETY : poignée créée par `start`.
            unsafe { windows_sys::Win32::Foundation::CloseHandle(self.stop.0) };
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::{Duration, Instant};

    #[test]
    fn conversion_seize_bits() {
        assert_eq!(to_s16(0.0), 0);
        assert_eq!(to_s16(1.0), 32767);
        assert_eq!(to_s16(-1.0), -32768);
        assert_eq!(to_s16(0.5 / 32768.0), 0);
        assert_eq!(to_s16(1.5 / 32768.0), 2);
    }

    /// Une phrase dite par la voix française de Windows (synthèse SAPI vers
    /// un fichier) est reconnue par la dictée, au rythme réel.
    #[test]
    fn dictee_reelle_en_francais() {
        let Some(fr) = valid_locales().into_iter().find(|l| l.id == 0x040c) else { return };
        let dir = std::env::temp_dir().join(format!("obs-rs-dictee-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("phrase.wav");
        let Some(pcm) = synth::speak_to_wav(&wav, "Bonjour à tous et bienvenue sur la chaîne.") else {
            let _ = std::fs::remove_dir_all(&dir);
            return;
        };
        let _ = std::fs::remove_dir_all(&dir);
        let (tx, rx) = channel();
        let r = Recognizer::start(fr.id, Box::new(move |t| tx.send(t).unwrap_or(()))).unwrap();
        // Laisse la dictée démarrer, puis la phrase et une seconde de
        // silence, par blocs de 10 ms.
        std::thread::sleep(Duration::from_millis(300));
        let rate = r.sample_rate() as usize;
        assert_eq!(rate, 16_000);
        let mut all = pcm;
        all.extend(std::iter::repeat_n(0i16, rate * 2));
        let start = Instant::now();
        for (i, chunk) in all.chunks(rate / 100).enumerate() {
            r.push(chunk);
            let due = start + Duration::from_millis(10 * i as u64);
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
        }
        let text = rx.recv_timeout(Duration::from_secs(10)).expect("une phrase reconnue");
        drop(r);
        let low = text.to_lowercase();
        assert!(low.contains("bonjour") && low.contains("bienvenue"), "{text}");
    }

    /// Synthèse vocale de SAPI vers un WAV mono 16 bits à 16 kHz.
    mod synth {
        use std::path::Path;
        use windows::Win32::Media::Audio::WAVEFORMATEX;
        use windows::Win32::Media::Speech::{
            IEnumSpObjectTokens, ISpObjectToken, ISpObjectTokenCategory, ISpStream, ISpVoice, SPCAT_VOICES,
            SPF_DEFAULT, SPFM_CREATE_ALWAYS, SpObjectTokenCategory, SpStream, SpVoice,
        };
        use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
        use windows::core::{GUID, HSTRING};

        const SPDFID_WAVEFORMATEX: GUID = GUID::from_u128(0xc31adbae_527f_4ff5_a230_f62bb61ff70c);

        pub fn speak_to_wav(path: &Path, text: &str) -> Option<Vec<i16>> {
            super::super::imp::with_com(|| {
                let f = WAVEFORMATEX {
                    wFormatTag: 1,
                    nChannels: 1,
                    nSamplesPerSec: 16_000,
                    nAvgBytesPerSec: 32_000,
                    nBlockAlign: 2,
                    wBitsPerSample: 16,
                    cbSize: 0,
                };
                // SAFETY : appels COM sur des objets valides.
                unsafe {
                    let voice: ISpVoice = CoCreateInstance(&SpVoice, None, CLSCTX_ALL).ok()?;
                    // Voix française (Hortense).
                    let cat: ISpObjectTokenCategory =
                        CoCreateInstance(&SpObjectTokenCategory, None, CLSCTX_ALL).ok()?;
                    cat.SetId(SPCAT_VOICES, false).ok()?;
                    let list: IEnumSpObjectTokens = cat.EnumTokens(&HSTRING::from("language=40c"), None).ok()?;
                    let mut token: Option<ISpObjectToken> = None;
                    list.Next(1, &mut token, None).ok()?;
                    voice.SetVoice(token.as_ref()?).ok()?;
                    let stream: ISpStream = CoCreateInstance(&SpStream, None, CLSCTX_ALL).ok()?;
                    let p = HSTRING::from(path.as_os_str());
                    stream
                        .BindToFile(
                            &p,
                            SPFM_CREATE_ALWAYS,
                            Some(&SPDFID_WAVEFORMATEX as *const GUID),
                            Some(&f as *const _),
                            0,
                        )
                        .ok()?;
                    voice.SetOutput(&stream, true).ok()?;
                    voice.Speak(&HSTRING::from(text), SPF_DEFAULT.0 as u32, None).ok()?;
                    voice.WaitUntilDone(u32::MAX).ok()?;
                    stream.Close().ok()?;
                }
                let bytes = std::fs::read(path).ok()?;
                let at = bytes.windows(4).position(|w| w == b"data")? + 8;
                Some(bytes[at..].as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c)).collect())
            })
        }
    }
}
