//! Capture d'un périphérique DirectShow, comme `libdshowcapture` : notre
//! filtre récepteur (`capture-filter.cpp` : `CaptureFilter`,
//! `CapturePin` et leurs énumérateurs), le montage du graphe
//! (`device.cpp` : `SetupVideoCapture`, `ConnectFilters`, `Start`,
//! `Receive`), le choix du type de média (`dshow-enum.cpp` :
//! `GetClosestVideoMediaType`) et le fil de `win-dshow.cpp`
//! (`DShowLoop`) qui exécute les actions dans l'ordre.

use crate::dshow::VideoDevice;

/// `DShow::VideoConfig` (sans les rappels).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VideoConfig {
    pub name: String,
    pub path: String,
    pub use_default_config: bool,
    pub cx: i32,
    pub cy_abs: i32,
    pub cy_flip: bool,
    pub frame_interval: i64,
    pub internal_format: i64,
    pub format: i64,
}

/// Une image reçue (`videoConfig.callback`) : la configuration du
/// périphérique au moment de l'image et celle retenue à l'activation
/// (`DShowInput::videoConfig`), que `OnVideoData` consulte toutes deux.
#[derive(Clone, Copy, Debug)]
pub struct VideoSample<'a> {
    pub data: &'a [u8],
    pub cx: i32,
    pub cy_abs: i32,
    pub cy_flip: bool,
    /// `config.format` (type de média courant).
    pub format: i64,
    /// `videoConfig.format` de la source, fixé à l'activation.
    pub activated_format: i64,
    pub start_time: i64,
    pub rotation: i32,
}

/// Images de la source ; `None` vaut `obs_source_output_video2(NULL)`
/// (désactivation, activation ratée).
pub type VideoCallback = Box<dyn FnMut(Option<&VideoSample>) + Send>;

/// `DShow::AudioFormat`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AudioFormat {
    #[default]
    Any,
    Unknown,
    Wave16bit,
    WaveFloat,
    Aac,
    Ac3,
    /// MPEG 1
    Mpga,
}

impl AudioFormat {
    /// Formats encodés (`>= 200`).
    pub fn encoded(self) -> bool {
        matches!(self, Self::Aac | Self::Ac3 | Self::Mpga)
    }
}

/// `DShow::AudioMode` : son capturé par la source, ou joué directement
/// par DirectShow sur le périphérique de sortie par défaut.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AudioMode {
    #[default]
    Capture,
    DirectSound,
    WaveOut,
}

impl AudioMode {
    /// `(AudioMode)obs_data_get_int(settings, "audio_output_mode")` : une
    /// valeur hors 0 et 2 prend le chemin DirectSound de `SetAudioConfig`.
    pub fn from_setting(v: i64) -> Self {
        match v {
            0 => Self::Capture,
            2 => Self::WaveOut,
            _ => Self::DirectSound,
        }
    }
}

/// `DShow::AudioConfig` (sans le rappel).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioConfig {
    pub name: String,
    pub path: String,
    pub use_default_config: bool,
    pub use_video_device: bool,
    pub use_separate_audio_filter: bool,
    pub sample_rate: i32,
    pub channels: i32,
    pub format: AudioFormat,
    pub mode: AudioMode,
    pub buffer: i32,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            name: String::new(),
            path: String::new(),
            use_default_config: true,
            use_video_device: false,
            use_separate_audio_filter: false,
            sample_rate: 0,
            channels: 0,
            format: AudioFormat::Any,
            mode: AudioMode::Capture,
            buffer: 0,
        }
    }
}

/// Ce que `UpdateAudioConfig` demande, d'après les réglages et le
/// périphérique vidéo retenu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AudioRequest {
    /// Le périphérique n'a pas de son et aucun autre n'est choisi :
    /// réussite, son inactif.
    NoAudio,
    /// Identifiant du périphérique audio choisi illisible : échec, son
    /// inactif.
    BadDeviceId,
    /// `SetAudioConfig` avec ces valeurs.
    Setup {
        /// Périphérique audio choisi (nom, chemin), sinon celui de la vidéo.
        custom: Option<(String, String)>,
        /// `deviceHasSeparateAudioFilter`
        separate: bool,
        mode: AudioMode,
        /// Fréquence du mixage d'OBS, demandée au périphérique.
        sample_rate: i32,
    },
}

/// Un paquet de son reçu (`audioConfig.callback`).
#[derive(Clone, Copy, Debug)]
pub struct AudioSample<'a> {
    pub data: &'a [u8],
    pub format: AudioFormat,
    pub channels: i32,
    pub sample_rate: i32,
    pub start_time: i64,
}

/// Son de la source (`OnAudioData`).
pub type AudioCallback = Box<dyn FnMut(&AudioSample) + Send>;

/// `BufferingType` du réglage « buffering ».
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Buffering {
    #[default]
    Auto,
    On,
    Off,
}

impl Buffering {
    /// `(BufferingType)obs_data_get_int(settings, "buffering")` : hors 0 et
    /// 1, la mise en tampon est coupée.
    pub fn from_setting(v: i64) -> Self {
        match v {
            0 => Self::Auto,
            1 => Self::On,
            _ => Self::Off,
        }
    }
}

/// `IsDelayedDevice` : H.264 / HEVC, ou cartes connues pour leur latence.
pub fn is_delayed_device(config: &VideoConfig) -> bool {
    let name = config.name.to_lowercase();
    config.format > crate::dshow::format::MJPEG
        || name.contains("elgato game capture hd")
        || name.contains("stream engine")
}

/// `EncodedDevice` (`dshow-device-defs.hpp`) : flux H.264 et son encodé
/// d'un périphérique qui sort du MPEG-2, avec les identifiants de paquets
/// à extraire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EncodedDevice {
    pub video_format: i64,
    pub video_pid: u32,
    pub width: i32,
    pub height: i32,
    pub frame_interval: i64,
    pub audio_format: AudioFormat,
    pub audio_pid: u32,
    pub samples_per_sec: u32,
}

/// `COMMON_ENCODED_*` : 720 × 480 à 59,94 i/s, son à 48 kHz.
const fn common_encoded(video_pid: u32, audio_format: AudioFormat, audio_pid: u32) -> EncodedDevice {
    EncodedDevice {
        video_format: crate::dshow::format::H264,
        video_pid,
        width: 720,
        height: 480,
        frame_interval: 10_010_000_000 / 60_000,
        audio_format,
        audio_pid,
        samples_per_sec: 48000,
    }
}

pub const HD_PVR1: EncodedDevice = common_encoded(0x1011, AudioFormat::Ac3, 0x1100);
pub const HD_PVR2: EncodedDevice = common_encoded(0x1011, AudioFormat::Aac, 0x1100);
pub const ROXIO: EncodedDevice = common_encoded(0x1011, AudioFormat::Aac, 0x010F);
pub const HD_PVR_ROCKET: EncodedDevice = common_encoded(0x07D1, AudioFormat::Aac, 0x07D2);
pub const AV_LGP: EncodedDevice = common_encoded(68, AudioFormat::Aac, 69);

/// Le périphérique encodé reconnu à son nom au début de
/// `SetupVideoCapture` (les autres se reconnaissent à leurs broches).
pub fn encoded_device(name: &str) -> Option<EncodedDevice> {
    if ["C875", "Prif Streambox", "C835"].iter().any(|n| name.contains(n)) {
        Some(AV_LGP)
    } else if name.contains("IT9910") {
        Some(HD_PVR_ROCKET)
    } else if name.contains("Hauppauge HD PVR Capture") {
        Some(HD_PVR1)
    } else {
        None
    }
}

/// `SetupExceptionVideoCapture` : sans broche de capture vidéo, une
/// broche « 656 » (HD PVR 2) ou « TS Out » (Roxio).
pub fn exception_device(has_pin: impl Fn(&str) -> bool) -> Option<EncodedDevice> {
    if has_pin("656") {
        Some(HD_PVR2)
    } else if has_pin("TS Out") {
        Some(ROXIO)
    } else {
        None
    }
}

/// `CreateDemuxVideoPin` : le `VIDEOINFOHEADER` (88 octets, à zéro hors
/// taille, source, durée d'image et compression) ; `None` hors H.264.
pub fn demux_video_format(d: &EncodedDevice) -> Option<Vec<u8>> {
    if d.video_format != crate::dshow::format::H264 {
        return None;
    }
    let mut v = vec![0u8; 88];
    // rcSource.right, rcSource.bottom
    v[8..12].copy_from_slice(&d.width.to_le_bytes());
    v[12..16].copy_from_slice(&d.height.to_le_bytes());
    v[40..48].copy_from_slice(&d.frame_interval.to_le_bytes());
    // bmiHeader : biSize, biWidth, biHeight, biCompression (`H264`).
    v[48..52].copy_from_slice(&40u32.to_le_bytes());
    v[52..56].copy_from_slice(&d.width.to_le_bytes());
    v[56..60].copy_from_slice(&d.height.to_le_bytes());
    v[64..68].copy_from_slice(b"H264");
    Some(v)
}

/// `AudioFormatToFormatTag`
pub fn demux_audio_tag(format: AudioFormat) -> Option<u16> {
    match format {
        AudioFormat::Aac => Some(0x00ff),
        AudioFormat::Ac3 => Some(0x2000),
        AudioFormat::Mpga => Some(0x0050),
        _ => None,
    }
}

/// `CreateDemuxAudioPin` : le `WAVEFORMATEX` (18 octets) en stéréo
/// 16 bits ; `None` pour un son non encodé.
pub fn demux_audio_format(d: &EncodedDevice) -> Option<Vec<u8>> {
    let tag = demux_audio_tag(d.audio_format)?;
    let mut w = vec![0u8; 18];
    w[0..2].copy_from_slice(&tag.to_le_bytes());
    w[2..4].copy_from_slice(&2u16.to_le_bytes());
    w[4..8].copy_from_slice(&d.samples_per_sec.to_le_bytes());
    w[14..16].copy_from_slice(&16u16.to_le_bytes());
    Some(w)
}

/// `SetRocketEnabled` : instance (code, 0) et `RocketPropStruct` (taille,
/// trois inconnus, code, un inconnu, activé).
pub fn rocket_property(enable: bool) -> ([u8; 8], [u8; 28]) {
    const CODE: u32 = 0x38384001;
    let mut inst = [0u8; 8];
    inst[0..4].copy_from_slice(&CODE.to_le_bytes());
    let mut prop = [0u8; 28];
    prop[0..4].copy_from_slice(&28u32.to_le_bytes());
    prop[16..20].copy_from_slice(&CODE.to_le_bytes());
    prop[24..28].copy_from_slice(&u32::from(enable).to_le_bytes());
    (inst, prop)
}

/// Ce que l'activation demande : `UpdateVideoConfig`, la demande de
/// `UpdateAudioConfig` et le réglage de `SetupBuffering`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Activation {
    pub video: VideoConfig,
    pub audio: AudioRequest,
    pub buffering: Buffering,
}

/// L'activation voulue, calculée sur la liste fraîche des périphériques
/// (`Device::EnumVideoDevices`), ou `None`.
pub type Configure = Box<dyn FnOnce(&[VideoDevice]) -> Option<Activation> + Send>;

/// `ClosestAudioMTCallback` : écarts de fréquence et de canaux d'une
/// capacité audio, comme l'original les compte.
pub fn audio_rating(rate: i32, channels: i32, cap: &AudioCaps) -> (i32, i32) {
    let r = if rate < cap.min_rate {
        cap.min_rate - rate
    } else if rate > cap.max_rate {
        rate - cap.max_rate
    } else if rate == cap.min_rate || rate == cap.max_rate {
        rate
    } else {
        0
    };
    let c = if channels < cap.min_channels {
        cap.min_channels - channels
    } else if channels == cap.min_channels {
        cap.min_channels
    } else if cap.max_channels > channels {
        channels - cap.max_channels
    } else if channels == cap.max_channels {
        channels
    } else {
        0
    };
    (r, c)
}

/// `DShow::AudioInfo` : une plage de capacités d'une broche audio.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AudioCaps {
    pub min_channels: i32,
    pub max_channels: i32,
    pub channels_granularity: i32,
    pub min_rate: i32,
    pub max_rate: i32,
    pub rate_granularity: i32,
    pub format: AudioFormat,
}

/// `DShow::DialogType` : les fenêtres de réglage du pilote dont OBS montre
/// le bouton (« Configurer la vidéo », « Réglages des entrées »).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialog {
    Video,
    Crossbar,
}

/// Issue de la dernière activation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// `Start` réussi, avec la configuration finale du périphérique.
    Started(VideoConfig),
    /// `Run` refusé : périphérique déjà utilisé (0x8007001F).
    InUse,
    /// Étape ratée (message du journal de libdshowcapture).
    Failed(String),
    /// Désactivé (`Deactivate`).
    Stopped,
}

/// `GetFormatRating`
pub fn format_rating(format: i64) -> i64 {
    use crate::dshow::format::*;
    if (I420..YVYU).contains(&format) {
        0
    } else if (YVYU..MJPEG).contains(&format) {
        5
    } else if format == MJPEG {
        10
    } else {
        15
    }
}

/// `ClampToGranularity`
pub fn clamp_to_granularity(val: i32, min: i32, granularity: i32) -> i32 {
    val - (val - min) % granularity.max(1)
}

/// Note d'une capacité pour `ClosestVideoMTCallback` : écarts de
/// largeur, de hauteur, d'intervalle, et note du format. `None` si le
/// format interne voulu ne correspond pas.
pub fn closest_rating(config: &VideoConfig, cap: &crate::dshow::VideoCap) -> Option<(i32, i32, i64, i64)> {
    if config.internal_format != crate::dshow::format::ANY && config.internal_format != cap.format {
        return None;
    }
    let x = if config.cx < cap.min_cx {
        cap.min_cx - config.cx
    } else if config.cx > cap.max_cx {
        config.cx - cap.max_cx
    } else {
        0
    };
    let (min_cy, max_cy) = (cap.min_cy.abs(), cap.max_cy.abs());
    let y = if config.cy_abs < min_cy {
        min_cy - config.cy_abs
    } else if config.cy_abs > max_cy {
        config.cy_abs - max_cy
    } else {
        0
    };
    let f = if config.frame_interval < cap.min_interval {
        cap.min_interval - config.frame_interval
    } else if config.frame_interval > cap.max_interval {
        config.frame_interval - cap.max_interval
    } else {
        0
    };
    Some((x, y, f, format_rating(cap.format)))
}

/// Capture d'un périphérique vidéo et de son son : un fil DirectShow à
/// lui (`DShowThread`), piloté par des actions en file.
pub struct Capture {
    #[cfg(windows)]
    inner: std::sync::Arc<imp::Inner>,
    #[cfg(windows)]
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Capture {
    /// Lance le fil ; aucune activation tant qu'`activate` n'est pas
    /// appelé.
    pub fn new(callback: VideoCallback, audio: AudioCallback) -> Self {
        #[cfg(windows)]
        {
            let (inner, thread) = imp::spawn(callback, audio);
            Self { inner, thread: Some(thread) }
        }
        #[cfg(not(windows))]
        {
            let _ = (callback, audio);
            Self {}
        }
    }

    /// `obs_source_audio_active` : vrai à la création, faux quand
    /// l'activation n'a pas de son.
    pub fn audio_active(&self) -> bool {
        #[cfg(windows)]
        {
            self.inner.audio_active.load(std::sync::atomic::Ordering::Acquire)
        }
        #[cfg(not(windows))]
        {
            true
        }
    }

    /// `obs_source_async_unbuffered` : décidé par `SetupBuffering` à
    /// chaque activation (faux à la création, comme libobs).
    pub fn unbuffered(&self) -> bool {
        #[cfg(windows)]
        {
            self.inner.unbuffered.load(std::sync::atomic::Ordering::Acquire)
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    /// `reactivateCallback` : vrai une fois quand le signal HDR de la carte
    /// a changé depuis l'activation ; la source se réactive alors
    /// (`OnReactivate` → `SetActive(true)`).
    pub fn take_reactivate(&self) -> bool {
        #[cfg(windows)]
        {
            self.inner.reactivate.swap(false, std::sync::atomic::Ordering::AcqRel)
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    /// Configuration audio retenue par la source (`audioConfig`).
    pub fn audio_config(&self) -> AudioConfig {
        #[cfg(windows)]
        {
            self.inner.audio.lock().unwrap_or_else(|e| e.into_inner()).clone()
        }
        #[cfg(not(windows))]
        {
            AudioConfig::default()
        }
    }

    /// `QueueActivate` : `Activate` (graphe refait, configuration,
    /// connexion, démarrage).
    pub fn activate(&self, configure: Configure) {
        #[cfg(windows)]
        self.inner.queue(imp::Action::Activate(configure));
        #[cfg(not(windows))]
        let _ = configure;
    }

    /// `Action::Deactivate` : graphe vidé, plus d'image.
    pub fn deactivate(&self) {
        #[cfg(windows)]
        self.inner.queue(imp::Action::Deactivate);
    }

    /// `Action::ConfigVideo` / `ConfigCrossbar1` : pages de propriétés du
    /// pilote, ouvertes par le fil du périphérique (`OpenDialog`).
    pub fn open_dialog(&self, dialog: Dialog) {
        #[cfg(windows)]
        self.inner.queue(imp::Action::Dialog(dialog));
        #[cfg(not(windows))]
        let _ = dialog;
    }

    /// Issue de la dernière action terminée.
    pub fn outcome(&self) -> Option<Outcome> {
        #[cfg(windows)]
        {
            self.inner.outcome.lock().unwrap_or_else(|e| e.into_inner()).clone()
        }
        #[cfg(not(windows))]
        {
            None
        }
    }

    /// Nombre d'actions exécutées par le fil (attente dans les tests).
    pub fn done(&self) -> u64 {
        #[cfg(windows)]
        {
            self.inner.done.load(std::sync::atomic::Ordering::Acquire)
        }
        #[cfg(not(windows))]
        {
            0
        }
    }
}

impl Drop for Capture {
    /// `~DShowInput` : la file ne garde que `Shutdown`, puis le fil est
    /// attendu.
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            self.inner.shutdown();
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }
}

#[cfg(windows)]
pub(crate) mod imp {
    use super::{
        AudioCallback, AudioCaps, AudioConfig, AudioFormat, AudioMode, AudioRequest, AudioSample, Buffering, Configure,
        Dialog, EncodedDevice, Outcome, VideoCallback, VideoConfig, VideoSample,
    };
    use crate::dshow::format;
    use crate::dshow::imp::{MediaType, capture_pin, devices, is_direction, pin_caps, pins, video_cap};
    use std::collections::VecDeque;
    use std::ffi::c_void;
    use std::mem::ManuallyDrop;
    use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex, OnceLock};
    use windows::Win32::Foundation::{E_NOTIMPL, E_POINTER, S_FALSE};
    use windows::Win32::Graphics::Gdi::BITMAPINFOHEADER;
    use windows::Win32::Media::DirectShow::{
        ALLOCATOR_PROPERTIES, AM_FILTER_MISC_FLAGS_IS_RENDERER, AM_KSCATEGORY_CROSSBAR, AUDIO_STREAM_CONFIG_CAPS,
        CameraControl_Roll, FILTER_INFO, FILTER_STATE, IAMBufferNegotiation, IAMCameraControl, IAMCrossbar,
        IAMFilterMiscFlags, IAMFilterMiscFlags_Impl, IAMStreamConfig, IBaseFilter, IBaseFilter_Impl,
        ICaptureGraphBuilder2, ICreateDevEnum, IEnumMediaTypes, IEnumMediaTypes_Impl, IEnumPins, IEnumPins_Impl,
        IFilterGraph, IGraphBuilder, IMediaControl, IMediaFilter_Impl, IMediaSample, IMemAllocator, IMemInputPin,
        IMemInputPin_Impl, IPin, IPin_Impl, PIN_DIRECTION, PIN_INFO, PINDIR_INPUT, PINDIR_OUTPUT, State_Paused,
        State_Running, State_Stopped, VFW_E_ALREADY_CONNECTED, VFW_E_NO_ALLOCATOR, VFW_E_NOT_CONNECTED,
        VFW_E_NOT_FOUND, VFW_E_NOT_STOPPED, VFW_E_TYPE_NOT_ACCEPTED,
    };
    use windows::Win32::Media::IReferenceClock;
    use windows::Win32::Media::KernelStreaming::{IKsPin, IKsPropertySet, KSMULTIPLE_ITEM};
    use windows::Win32::Media::MediaFoundation::{
        AM_MEDIA_TYPE, CLSID_AudioInputDeviceCategory, CLSID_CaptureGraphBuilder2, CLSID_FilterGraph,
        CLSID_SystemDeviceEnum, CLSID_VideoInputDeviceCategory, FORMAT_VideoInfo, FORMAT_VideoInfo2,
        FORMAT_WaveFormatEx, MEDIASUBTYPE_ARGB32, MEDIASUBTYPE_RGB24, MEDIASUBTYPE_RGB32, MEDIASUBTYPE_UYVY,
        MEDIASUBTYPE_YUY2, MEDIASUBTYPE_YVYU, MEDIATYPE_Audio, MEDIATYPE_Video, PIN_CATEGORY_CAPTURE, VIDEOINFOHEADER,
        VIDEOINFOHEADER2,
    };
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemAlloc,
        CoTaskMemFree, CoUninitialize, IEnumMoniker, IMoniker,
    };
    use windows::core::{BOOL, ComObject, Error, GUID, HRESULT, Interface, OutRef, PCWSTR, PWSTR, Ref, implement};
    use windows_core::IUnknownImpl;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{CreateSemaphoreW, INFINITE, ReleaseSemaphore};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT, TranslateMessage,
    };

    /// `KSMEDIUMSETID_Standard`
    const KSMEDIUMSETID_STANDARD: GUID = GUID::from_u128(0x4747b320_62ce_11cf_a5d6_28db04c10000);
    /// `CLSID_DSoundRender`
    const CLSID_DSOUND_RENDER: GUID = GUID::from_u128(0x79376820_07d0_11cf_a24d_0020afd79767);
    /// `CLSID_AudioRender` (waveOut)
    const CLSID_AUDIO_RENDER: GUID = GUID::from_u128(0xe30629d1_27e5_11ce_875d_00608cb78066);
    /// `WAVE_FORMAT_RAW_AAC1`, `WAVE_FORMAT_DVM` (AC-3), `WAVE_FORMAT_MPEG`.
    const WAVE_FORMAT_RAW_AAC1: u16 = 0x00ff;
    const WAVE_FORMAT_DVM: u16 = 0x2000;
    const WAVE_FORMAT_MPEG: u16 = 0x0050;
    /// `sizeof(WAVEFORMATEX)`
    const WAVEFORMATEX_SIZE: usize = 18;
    /// `DEMUX_VIDEO_PIN`, `DEMUX_AUDIO_PIN`
    const DEMUX_VIDEO_PIN: &str = "Demuxer Video Pin";
    const DEMUX_AUDIO_PIN: &str = "Demuxer Audio Pin";
    /// `RocketEncoderGUID` et la propriété qui allume l'encodeur.
    const ROCKET_ENCODER: GUID = GUID::from_u128(0x99100000_a330_11e1_a380_991068640000);
    const ROCKET_ENABLE_ID: u32 = 0x9910E001;
    /// `ROCKET_WAIT_TIME_MS` : sans ce délai l'encodeur ne rend rien, ou
    /// reste allumé jusqu'à ce qu'on le débranche.
    const ROCKET_WAIT: std::time::Duration = std::time::Duration::from_millis(5000);

    // ------------------------------------------------------------------
    // Types de média possédés (`DShow::MediaType`).

    /// Copie d'un `AM_MEDIA_TYPE` et de son bloc de format.
    #[derive(Clone, Debug, Default)]
    pub(crate) struct Mt {
        pub(crate) major: GUID,
        pub(crate) sub: GUID,
        fixed: BOOL,
        temporal: BOOL,
        sample_size: u32,
        pub(crate) formattype: GUID,
        pub(crate) format: Vec<u8>,
    }

    impl Mt {
        /// `CopyMediaType` vers une copie à nous.
        pub(crate) fn from_raw(m: &AM_MEDIA_TYPE) -> Self {
            let format = if m.pbFormat.is_null() || m.cbFormat == 0 {
                Vec::new()
            } else {
                // SAFETY: bloc de format de `cbFormat` octets rendu par DirectShow.
                unsafe { std::slice::from_raw_parts(m.pbFormat, m.cbFormat as usize) }.to_vec()
            };
            Self {
                major: m.majortype,
                sub: m.subtype,
                fixed: m.bFixedSizeSamples,
                temporal: m.bTemporalCompression,
                sample_size: m.lSampleSize,
                formattype: m.formattype,
                format,
            }
        }

        /// Vue `AM_MEDIA_TYPE` empruntée (lecture seule par l'appelé).
        pub(crate) fn view(&self) -> AM_MEDIA_TYPE {
            AM_MEDIA_TYPE {
                majortype: self.major,
                subtype: self.sub,
                bFixedSizeSamples: self.fixed,
                bTemporalCompression: self.temporal,
                lSampleSize: self.sample_size,
                formattype: self.formattype,
                pUnk: ManuallyDrop::new(None),
                cbFormat: self.format.len() as u32,
                pbFormat: if self.format.is_empty() { std::ptr::null_mut() } else { self.format.as_ptr() as *mut u8 },
            }
        }

        /// `CopyMediaType` dans une structure de l'appelant (format
        /// alloué par `CoTaskMemAlloc`).
        ///
        /// # Safety
        /// `out` pointe sur un `AM_MEDIA_TYPE` inscriptible.
        unsafe fn copy_into(&self, out: *mut AM_MEDIA_TYPE) -> windows::core::Result<()> {
            let mut m = self.view();
            if !self.format.is_empty() {
                // SAFETY: allocation COM de la taille du format, remplie aussitôt.
                let p = unsafe { CoTaskMemAlloc(self.format.len()) } as *mut u8;
                if p.is_null() {
                    return Err(windows::Win32::Foundation::E_OUTOFMEMORY.into());
                }
                // SAFETY: tampon de `len` octets alloué juste avant.
                unsafe { std::ptr::copy_nonoverlapping(self.format.as_ptr(), p, self.format.len()) };
                m.pbFormat = p;
            }
            // SAFETY: l'appelant fournit une structure inscriptible.
            unsafe { std::ptr::write(out, m) };
            Ok(())
        }

        /// `MediaType::Duplicate` (`CreateMediaType`) : structure et
        /// format alloués par COM, libérés par l'appelant.
        fn duplicate(&self) -> *mut AM_MEDIA_TYPE {
            // SAFETY: allocation COM d'une structure, remplie par copy_into.
            let p = unsafe { CoTaskMemAlloc(size_of::<AM_MEDIA_TYPE>()) } as *mut AM_MEDIA_TYPE;
            if p.is_null() {
                return p;
            }
            // SAFETY: structure de la bonne taille, allouée juste avant.
            if unsafe { self.copy_into(p) }.is_err() {
                // SAFETY: rendue aussitôt, rien d'autre ne la tient.
                unsafe { CoTaskMemFree(Some(p as *const c_void)) };
                return std::ptr::null_mut();
            }
            p
        }

        /// Position de `bmiHeader` (`GetBitmapInfoHeader`).
        fn bitmap_offset(&self) -> Option<usize> {
            if self.formattype == FORMAT_VideoInfo && self.format.len() >= size_of::<VIDEOINFOHEADER>() {
                Some(std::mem::offset_of!(VIDEOINFOHEADER, bmiHeader))
            } else if self.formattype == FORMAT_VideoInfo2 && self.format.len() >= size_of::<VIDEOINFOHEADER2>() {
                Some(std::mem::offset_of!(VIDEOINFOHEADER2, bmiHeader))
            } else {
                None
            }
        }

        pub(crate) fn bitmap(&self) -> Option<BITMAPINFOHEADER> {
            let o = self.bitmap_offset()?;
            // SAFETY: le bloc contient l'en-tête entier (taille vérifiée).
            Some(unsafe { std::ptr::read_unaligned(self.format[o..].as_ptr() as *const BITMAPINFOHEADER) })
        }

        fn set_i32(&mut self, at: usize, v: i32) {
            self.format[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }

        fn set_size(&mut self, width: Option<i32>, height: Option<i32>) {
            let Some(o) = self.bitmap_offset() else { return };
            if let Some(w) = width {
                self.set_i32(o + std::mem::offset_of!(BITMAPINFOHEADER, biWidth), w);
            }
            if let Some(h) = height {
                self.set_i32(o + std::mem::offset_of!(BITMAPINFOHEADER, biHeight), h);
            }
        }

        /// `vih->AvgTimePerFrame` (même place dans `VIDEOINFOHEADER2`).
        pub(crate) fn avg_time_per_frame(&self) -> i64 {
            let o = std::mem::offset_of!(VIDEOINFOHEADER, AvgTimePerFrame);
            self.format.get(o..o + 8).map_or(0, |b| i64::from_le_bytes(b.try_into().unwrap_or_default()))
        }

        fn set_avg_time_per_frame(&mut self, v: i64) {
            let o = std::mem::offset_of!(VIDEOINFOHEADER, AvgTimePerFrame);
            if let Some(b) = self.format.get_mut(o..o + 8) {
                b.copy_from_slice(&v.to_le_bytes());
            }
        }

        /// Champ `u16` / `u32` du `WAVEFORMATEX`, s'il est entier.
        fn wave_u16(&self, at: usize) -> Option<u16> {
            if self.formattype != FORMAT_WaveFormatEx || self.format.len() < 16 {
                return None;
            }
            self.format.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]))
        }

        fn wave_u32(&self, at: usize) -> Option<u32> {
            if self.formattype != FORMAT_WaveFormatEx || self.format.len() < 16 {
                return None;
            }
            self.format.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        }

        fn set_wave(&mut self, at: usize, bytes: &[u8]) {
            if let Some(b) = self.format.get_mut(at..at + bytes.len()) {
                b.copy_from_slice(bytes);
            }
        }

        /// `GetMediaTypeVFormat` : `None` hors vidéo (format laissé tel
        /// quel), `UNKNOWN` pour un sous-type inconnu.
        fn vformat(&self) -> Option<i64> {
            if self.major != MEDIATYPE_Video {
                return None;
            }
            let bi = self.bitmap().map(|b| b.biCompression);
            Some(crate::dshow::subtype_format(self.sub.to_u128(), bi).unwrap_or(format::UNKNOWN))
        }
    }

    // ------------------------------------------------------------------
    // Filtre récepteur (`capture-filter.cpp`).

    /// `PinCaptureInfo`
    struct PinCaptureInfo {
        callback: Box<dyn Fn(&IMediaSample)>,
        major: GUID,
        sub: GUID,
    }

    #[implement(IPin, IMemInputPin)]
    struct CapturePin {
        info: PinCaptureInfo,
        /// `CaptureFilter *filter` : pointeur non possédé.
        filter: *mut c_void,
        state: Arc<AtomicI32>,
        connected: Mutex<Option<IPin>>,
        media: Mutex<Mt>,
        flushing: AtomicBool,
    }

    const CAPTURE_PIN_NAME: &str = "Capture Pin";

    fn wide_into(dst: &mut [u16], s: &str) {
        for (d, c) in dst.iter_mut().zip(s.encode_utf16().chain(std::iter::once(0))) {
            *d = c;
        }
    }

    fn co_wide(s: &str) -> windows::core::Result<PWSTR> {
        let w: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: allocation COM de la chaîne, rendue à l'appelant.
        let p = unsafe { CoTaskMemAlloc(w.len() * 2) } as *mut u16;
        if p.is_null() {
            return Err(windows::Win32::Foundation::E_OUTOFMEMORY.into());
        }
        // SAFETY: tampon de `w.len()` caractères alloué juste avant.
        unsafe { std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len()) };
        Ok(PWSTR(p))
    }

    fn s_false() -> Error {
        Error::from_hresult(S_FALSE)
    }

    impl CapturePin {
        /// `IsValidMediaType`
        fn valid(&self, pmt: &AM_MEDIA_TYPE) -> bool {
            if !pmt.pbFormat.is_null() {
                if pmt.subtype != self.info.sub || pmt.majortype != self.info.major {
                    return false;
                }
                if self.info.major == MEDIATYPE_Video {
                    let mt = Mt::from_raw(pmt);
                    match mt.bitmap() {
                        Some(b) if b.biHeight != 0 && b.biWidth != 0 => {}
                        _ => return false,
                    }
                }
            }
            true
        }

        fn running(&self) -> bool {
            self.state.load(Ordering::Acquire) == State_Running.0
        }
    }

    impl IPin_Impl for CapturePin_Impl {
        fn Connect(&self, _receive: Ref<IPin>, pmt: *const AM_MEDIA_TYPE) -> windows::core::Result<()> {
            if self.running() {
                return Err(VFW_E_NOT_STOPPED.into());
            }
            if self.connected.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
                return Err(VFW_E_ALREADY_CONNECTED.into());
            }
            // SAFETY: type de média de l'appelant, ou nul.
            let Some(pmt) = (unsafe { pmt.as_ref() }) else { return Ok(()) };
            if pmt.majortype != GUID::zeroed() && pmt.majortype != self.info.major {
                return Err(s_false());
            }
            if pmt.majortype == self.info.major && !self.valid(pmt) {
                return Err(s_false());
            }
            Ok(())
        }

        fn ReceiveConnection(&self, connector: Ref<IPin>, pmt: *const AM_MEDIA_TYPE) -> windows::core::Result<()> {
            if self.state.load(Ordering::Acquire) != State_Stopped.0 {
                return Err(VFW_E_NOT_STOPPED.into());
            }
            // SAFETY: type de média de l'appelant, ou nul.
            let (Some(connector), Some(m)) = (connector.cloned(), unsafe { pmt.as_ref() }) else {
                return Err(E_POINTER.into());
            };
            if self.connected.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
                return Err(VFW_E_ALREADY_CONNECTED.into());
            }
            if self.QueryAccept(pmt) != windows::Win32::Foundation::S_OK {
                return Err(VFW_E_TYPE_NOT_ACCEPTED.into());
            }
            *self.connected.lock().unwrap_or_else(|e| e.into_inner()) = Some(connector);
            *self.media.lock().unwrap_or_else(|e| e.into_inner()) = Mt::from_raw(m);
            Ok(())
        }

        fn Disconnect(&self) -> windows::core::Result<()> {
            match self.connected.lock().unwrap_or_else(|e| e.into_inner()).take() {
                Some(_) => Ok(()),
                None => Err(s_false()),
            }
        }

        fn ConnectedTo(&self) -> windows::core::Result<IPin> {
            self.connected.lock().unwrap_or_else(|e| e.into_inner()).clone().ok_or_else(|| VFW_E_NOT_CONNECTED.into())
        }

        fn ConnectionMediaType(&self, pmt: *mut AM_MEDIA_TYPE) -> windows::core::Result<()> {
            if self.connected.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
                return Err(VFW_E_NOT_CONNECTED.into());
            }
            if pmt.is_null() {
                return Err(E_POINTER.into());
            }
            // SAFETY: structure de l'appelant, non nulle.
            unsafe { self.media.lock().unwrap_or_else(|e| e.into_inner()).copy_into(pmt) }
        }

        fn QueryPinInfo(&self, pinfo: *mut PIN_INFO) -> windows::core::Result<()> {
            // SAFETY: structure de l'appelant ; le filtre est tenu par le
            // graphe tant que la broche existe.
            unsafe {
                let filter = IBaseFilter::from_raw_borrowed(&self.filter).cloned();
                let mut name = [0u16; 128];
                wide_into(
                    &mut name,
                    if self.info.major == MEDIATYPE_Video { "Video Capture" } else { "Audio Capture" },
                );
                std::ptr::write(
                    pinfo,
                    PIN_INFO { pFilter: ManuallyDrop::new(filter), dir: PINDIR_INPUT, achName: name },
                );
            }
            Ok(())
        }

        fn QueryDirection(&self) -> windows::core::Result<PIN_DIRECTION> {
            Ok(PINDIR_INPUT)
        }

        fn QueryId(&self) -> windows::core::Result<PWSTR> {
            co_wide(CAPTURE_PIN_NAME)
        }

        fn QueryAccept(&self, pmt: *const AM_MEDIA_TYPE) -> HRESULT {
            // SAFETY: type de média de l'appelant.
            let Some(m) = (unsafe { pmt.as_ref() }) else { return E_POINTER };
            if m.majortype != self.info.major || !self.valid(m) {
                return S_FALSE;
            }
            if self.connected.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
                *self.media.lock().unwrap_or_else(|e| e.into_inner()) = Mt::from_raw(m);
            }
            windows::Win32::Foundation::S_OK
        }

        fn EnumMediaTypes(&self) -> windows::core::Result<IEnumMediaTypes> {
            Ok(CaptureEnumMediaTypes { pin: self.to_object(), cur: AtomicU32::new(0) }.into())
        }

        fn QueryInternalConnections(&self, _a: OutRef<IPin>, _n: *mut u32) -> windows::core::Result<()> {
            Err(E_NOTIMPL.into())
        }

        fn EndOfStream(&self) -> windows::core::Result<()> {
            Ok(())
        }

        fn BeginFlush(&self) -> windows::core::Result<()> {
            self.flushing.store(true, Ordering::Release);
            Ok(())
        }

        fn EndFlush(&self) -> windows::core::Result<()> {
            self.flushing.store(false, Ordering::Release);
            Ok(())
        }

        fn NewSegment(&self, _start: i64, _stop: i64, _rate: f64) -> windows::core::Result<()> {
            Ok(())
        }
    }

    impl IMemInputPin_Impl for CapturePin_Impl {
        fn GetAllocator(&self) -> windows::core::Result<IMemAllocator> {
            Err(VFW_E_NO_ALLOCATOR.into())
        }

        fn NotifyAllocator(&self, _a: Ref<IMemAllocator>, _read_only: BOOL) -> windows::core::Result<()> {
            Ok(())
        }

        fn GetAllocatorRequirements(
            &self,
        ) -> windows::core::Result<windows::Win32::Media::DirectShow::ALLOCATOR_PROPERTIES> {
            Err(E_NOTIMPL.into())
        }

        fn Receive(&self, sample: Ref<IMediaSample>) -> windows::core::Result<()> {
            if self.flushing.load(Ordering::Acquire) {
                return Err(s_false());
            }
            if let Ok(s) = sample.ok() {
                (self.info.callback)(s);
            }
            Ok(())
        }

        fn ReceiveMultiple(&self, samples: *const Option<IMediaSample>, n: i32) -> windows::core::Result<i32> {
            if self.flushing.load(Ordering::Acquire) {
                return Err(s_false());
            }
            for i in 0..n.max(0) as usize {
                // SAFETY: tableau de `n` échantillons fourni par l'appelant.
                if let Some(s) = unsafe { &*samples.add(i) } {
                    (self.info.callback)(s);
                }
            }
            Ok(n)
        }

        fn ReceiveCanBlock(&self) -> windows::core::Result<()> {
            Err(s_false())
        }
    }

    #[implement(IBaseFilter, IAMFilterMiscFlags)]
    struct CaptureFilter {
        state: Arc<AtomicI32>,
        pin: OnceLock<ComObject<CapturePin>>,
        graph: Mutex<Option<IFilterGraph>>,
    }

    const FILTER_NAME: &str = "Capture Filter";

    impl CaptureFilter {
        /// `new CaptureFilter(info)` : le filtre et sa broche.
        fn create(info: PinCaptureInfo) -> IBaseFilter {
            let state = Arc::new(AtomicI32::new(State_Stopped.0));
            let filter =
                ComObject::new(CaptureFilter { state: state.clone(), pin: OnceLock::new(), graph: Mutex::new(None) });
            let base: IBaseFilter = filter.to_interface();
            let mt = Mt { major: info.major, ..Mt::default() };
            let pin = ComObject::new(CapturePin {
                info,
                filter: base.as_raw(),
                state,
                connected: Mutex::new(None),
                media: Mutex::new(mt),
                flushing: AtomicBool::new(false),
            });
            let _ = filter.pin.set(pin);
            base
        }
    }

    impl windows::Win32::System::Com::IPersist_Impl for CaptureFilter_Impl {
        fn GetClassID(&self) -> windows::core::Result<GUID> {
            Err(E_NOTIMPL.into())
        }
    }

    impl IMediaFilter_Impl for CaptureFilter_Impl {
        fn Stop(&self) -> windows::core::Result<()> {
            self.state.store(State_Stopped.0, Ordering::Release);
            Ok(())
        }

        fn Pause(&self) -> windows::core::Result<()> {
            self.state.store(State_Paused.0, Ordering::Release);
            Ok(())
        }

        fn Run(&self, _start: i64) -> windows::core::Result<()> {
            self.state.store(State_Running.0, Ordering::Release);
            Ok(())
        }

        fn GetState(&self, _ms: u32) -> windows::core::Result<FILTER_STATE> {
            Ok(FILTER_STATE(self.state.load(Ordering::Acquire)))
        }

        fn SetSyncSource(&self, _clock: Ref<IReferenceClock>) -> windows::core::Result<()> {
            Ok(())
        }

        /// Pas d'horloge : NOERROR et un pointeur nul.
        fn GetSyncSource(&self) -> windows::core::Result<IReferenceClock> {
            Err(Error::from_hresult(windows::Win32::Foundation::S_OK))
        }
    }

    impl IBaseFilter_Impl for CaptureFilter_Impl {
        fn EnumPins(&self) -> windows::core::Result<IEnumPins> {
            Ok(CaptureEnumPins { filter: self.to_object(), cur: AtomicU32::new(0) }.into())
        }

        fn FindPin(&self, id: &PCWSTR) -> windows::core::Result<IPin> {
            if id.is_null() {
                return Err(E_POINTER.into());
            }
            // SAFETY: chaîne terminée par un zéro, fournie par l'appelant.
            if unsafe { id.to_string() }.is_ok_and(|s| s == CAPTURE_PIN_NAME)
                && let Some(p) = self.pin.get()
            {
                return Ok(p.to_interface());
            }
            Err(VFW_E_NOT_FOUND.into())
        }

        fn QueryFilterInfo(&self, pinfo: *mut FILTER_INFO) -> windows::core::Result<()> {
            let mut name = [0u16; 128];
            wide_into(&mut name, FILTER_NAME);
            let graph = self.graph.lock().unwrap_or_else(|e| e.into_inner()).clone();
            // SAFETY: structure de l'appelant.
            unsafe { std::ptr::write(pinfo, FILTER_INFO { achName: name, pGraph: ManuallyDrop::new(graph) }) };
            Ok(())
        }

        fn JoinFilterGraph(&self, graph: Ref<IFilterGraph>, _name: &PCWSTR) -> windows::core::Result<()> {
            *self.graph.lock().unwrap_or_else(|e| e.into_inner()) = graph.cloned();
            Ok(())
        }

        fn QueryVendorInfo(&self) -> windows::core::Result<PWSTR> {
            Err(E_NOTIMPL.into())
        }
    }

    impl IAMFilterMiscFlags_Impl for CaptureFilter_Impl {
        fn GetMiscFlags(&self) -> u32 {
            AM_FILTER_MISC_FLAGS_IS_RENDERER.0 as u32
        }
    }

    #[implement(IEnumPins)]
    struct CaptureEnumPins {
        filter: ComObject<CaptureFilter>,
        cur: AtomicU32,
    }

    impl IEnumPins_Impl for CaptureEnumPins_Impl {
        fn Next(&self, n: u32, pins: *mut Option<IPin>, fetched: *mut u32) -> HRESULT {
            let mut got = 0;
            if self.cur.load(Ordering::Acquire) == 0
                && n > 0
                && let Some(p) = self.filter.pin.get()
            {
                // SAFETY: tableau d'au moins un élément fourni par l'appelant.
                unsafe { std::ptr::write(pins, Some(p.to_interface())) };
                got = 1;
                self.cur.fetch_add(1, Ordering::AcqRel);
            }
            if !fetched.is_null() {
                // SAFETY: compteur de sortie de l'appelant.
                unsafe { *fetched = got };
            }
            if got == n { windows::Win32::Foundation::S_OK } else { S_FALSE }
        }

        fn Skip(&self, n: u32) -> windows::core::Result<()> {
            if self.cur.fetch_add(n, Ordering::AcqRel) + n > 1 { Err(s_false()) } else { Ok(()) }
        }

        fn Reset(&self) -> windows::core::Result<()> {
            self.cur.store(0, Ordering::Release);
            Ok(())
        }

        fn Clone(&self) -> windows::core::Result<IEnumPins> {
            Ok(CaptureEnumPins { filter: self.filter.clone(), cur: AtomicU32::new(self.cur.load(Ordering::Acquire)) }
                .into())
        }
    }

    #[implement(IEnumMediaTypes)]
    struct CaptureEnumMediaTypes {
        pin: ComObject<CapturePin>,
        cur: AtomicU32,
    }

    impl IEnumMediaTypes_Impl for CaptureEnumMediaTypes_Impl {
        fn Next(&self, n: u32, types: *mut *mut AM_MEDIA_TYPE, fetched: *mut u32) -> HRESULT {
            let mut got = 0;
            if self.cur.load(Ordering::Acquire) == 0 && n > 0 {
                let dup = self.pin.media.lock().unwrap_or_else(|e| e.into_inner()).duplicate();
                // SAFETY: tableau d'au moins un élément fourni par l'appelant.
                unsafe { *types = dup };
                got = 1;
                self.cur.fetch_add(1, Ordering::AcqRel);
            }
            if !fetched.is_null() {
                // SAFETY: compteur de sortie de l'appelant.
                unsafe { *fetched = got };
            }
            if got == n { windows::Win32::Foundation::S_OK } else { S_FALSE }
        }

        fn Skip(&self, n: u32) -> windows::core::Result<()> {
            if self.cur.fetch_add(n, Ordering::AcqRel) + n > 1 { Err(s_false()) } else { Ok(()) }
        }

        fn Reset(&self) -> windows::core::Result<()> {
            self.cur.store(0, Ordering::Release);
            Ok(())
        }

        /// Comme l'original, le clone repart du début.
        fn Clone(&self) -> windows::core::Result<IEnumMediaTypes> {
            Ok(CaptureEnumMediaTypes { pin: self.pin.clone(), cur: AtomicU32::new(0) }.into())
        }
    }

    // ------------------------------------------------------------------
    // Réception (`HDevice::Receive`), sur le fil du périphérique.

    /// Commande de caméra lue à chaque image (rotation de la StreamCam).
    struct Camera(IAMCameraControl);
    // SAFETY: interface du filtre de capture, appelée depuis son propre
    // fil de diffusion comme le fait libdshowcapture.
    unsafe impl Send for Camera {}

    /// Propriétés du pilote de la carte, lues à chaque image.
    struct Vendor(IKsPropertySet);
    // SAFETY: interface du filtre de capture, appelée depuis son fil de
    // diffusion comme le fait libdshowcapture.
    unsafe impl Send for Vendor {}

    struct Recv {
        config: VideoConfig,
        activated_format: i64,
        media: Mt,
        encoded: Vec<u8>,
        last_start: i64,
        last_stop: i64,
        camera: Option<Camera>,
        callback: Arc<Mutex<VideoCallback>>,
        vendor: Option<Vendor>,
        /// `deviceHdrSignal`
        hdr_signal: bool,
        /// `reactivatePending` du périphérique (son compris).
        pending: Arc<AtomicBool>,
        /// `reactivateCallback`
        reactivate: Arc<AtomicBool>,
    }

    /// `ConvertVideoSettings`
    fn convert_video_settings(config: &mut VideoConfig, mt: &Mt) {
        let Some(b) = mt.bitmap() else { return };
        config.cx = b.biWidth;
        config.cy_abs = b.biHeight.abs();
        config.cy_flip = b.biHeight < 0;
        config.frame_interval = mt.avg_time_per_frame();
        let same = config.internal_format == config.format;
        if let Some(f) = mt.vformat() {
            config.internal_format = f;
        }
        if same {
            config.format = config.internal_format;
        }
    }

    impl Recv {
        fn send(&self, data: &[u8], start: i64, roll: i32) {
            if data.is_empty() {
                return;
            }
            let s = VideoSample {
                data,
                cx: self.config.cx,
                cy_abs: self.config.cy_abs,
                cy_flip: self.config.cy_flip,
                format: self.config.format,
                activated_format: self.activated_format,
                start_time: start,
                rotation: roll,
            };
            (self.callback.lock().unwrap_or_else(|e| e.into_inner()))(Some(&s));
        }

        fn receive(&mut self, sample: &IMediaSample) {
            if self.pending.load(Ordering::Acquire) {
                return;
            }
            let encoded = self.config.format >= format::MJPEG;
            let mut roll = 0i32;
            if let Some(cam) = &self.camera {
                let mut flags = 0;
                // SAFETY: lecture d'une propriété de la caméra.
                let _ = unsafe { cam.0.Get(CameraControl_Roll.0, &mut roll, &mut flags) };
            }
            // Signal HDR de la carte changé : encodeur réglé, réactivation
            // demandée, plus aucun échantillon d'ici là.
            if let Some(v) = &self.vendor {
                let hdr = crate::dshow_vendor::imp::is_vendor_video_hdr(&v.0);
                if hdr != self.hdr_signal {
                    self.hdr_signal = hdr;
                    crate::dshow_vendor::imp::set_vendor_video_format(&v.0, hdr);
                    self.reactivate.store(true, Ordering::Release);
                    self.pending.store(true, Ordering::Release);
                    return;
                }
            }
            // SAFETY: type de média joint à l'échantillon (S_FALSE : nul).
            if let Ok(p) = unsafe { sample.GetMediaType() }
                && !p.is_null()
            {
                let owned = MediaType(p);
                self.media = Mt::from_raw(owned.get());
                convert_video_settings(&mut self.config, &self.media);
            }
            // SAFETY: simples lectures sur l'échantillon reçu.
            let size = unsafe { sample.GetActualDataLength() };
            if size <= 0 {
                return;
            }
            // SAFETY: tampon de l'échantillon, valable pendant Receive.
            let Ok(ptr) = (unsafe { sample.GetPointer() }) else { return };
            let (mut start, mut stop) = (0i64, 0i64);
            // SAFETY: deux horodatages de sortie.
            let has_time = unsafe { sample.GetTime(&mut start, &mut stop) }.is_ok();
            // SAFETY: `size` octets au moins dans le tampon de l'échantillon.
            let data = unsafe { std::slice::from_raw_parts(ptr, size as usize) };
            if encoded {
                // Les paquets horodatés ouvrent un groupe de segments.
                if has_time {
                    let bytes = std::mem::take(&mut self.encoded);
                    self.send(&bytes, self.last_start, roll);
                    self.last_start = start;
                    self.last_stop = stop;
                }
                self.encoded.extend_from_slice(data);
            } else if has_time {
                self.send(data, start, roll);
            }
        }
    }

    /// `ConvertAudioSettings`
    fn convert_audio_settings(config: &mut AudioConfig, mt: &Mt) {
        // WAVEFORMATEX : wFormatTag 0, nChannels 2, nSamplesPerSec 4,
        // wBitsPerSample 14.
        let (Some(tag), Some(ch), Some(rate), Some(bits)) =
            (mt.wave_u16(0), mt.wave_u16(2), mt.wave_u32(4), mt.wave_u16(14))
        else {
            return;
        };
        config.sample_rate = rate as i32;
        config.channels = i32::from(ch);
        config.format = match (tag, bits) {
            (WAVE_FORMAT_RAW_AAC1, _) => AudioFormat::Aac,
            (WAVE_FORMAT_DVM, _) => AudioFormat::Ac3,
            (WAVE_FORMAT_MPEG, _) => AudioFormat::Mpga,
            (_, 16) => AudioFormat::Wave16bit,
            (_, 32) => AudioFormat::WaveFloat,
            _ => AudioFormat::Unknown,
        };
    }

    /// Réception du son (`HDevice::Receive(false, …)`).
    struct AudioRecv {
        config: AudioConfig,
        media: Mt,
        encoded: Vec<u8>,
        last_start: i64,
        callback: Arc<Mutex<AudioCallback>>,
        pending: Arc<AtomicBool>,
    }

    impl AudioRecv {
        fn send(&self, data: &[u8], start: i64) {
            if data.is_empty() {
                return;
            }
            let s = AudioSample {
                data,
                format: self.config.format,
                channels: self.config.channels,
                sample_rate: self.config.sample_rate,
                start_time: start,
            };
            (self.callback.lock().unwrap_or_else(|e| e.into_inner()))(&s);
        }

        fn receive(&mut self, sample: &IMediaSample) {
            if self.pending.load(Ordering::Acquire) {
                return;
            }
            let encoded = self.config.format.encoded();
            // SAFETY: type de média joint à l'échantillon (S_FALSE : nul).
            if let Ok(p) = unsafe { sample.GetMediaType() }
                && !p.is_null()
            {
                let owned = MediaType(p);
                self.media = Mt::from_raw(owned.get());
                convert_audio_settings(&mut self.config, &self.media);
            }
            // SAFETY: simples lectures sur l'échantillon reçu.
            let size = unsafe { sample.GetActualDataLength() };
            if size <= 0 {
                return;
            }
            // SAFETY: tampon de l'échantillon, valable pendant Receive.
            let Ok(ptr) = (unsafe { sample.GetPointer() }) else { return };
            let (mut start, mut stop) = (0i64, 0i64);
            // SAFETY: deux horodatages de sortie.
            let has_time = unsafe { sample.GetTime(&mut start, &mut stop) }.is_ok();
            // SAFETY: `size` octets au moins dans le tampon de l'échantillon.
            let data = unsafe { std::slice::from_raw_parts(ptr, size as usize) };
            if encoded {
                if has_time {
                    let bytes = std::mem::take(&mut self.encoded);
                    self.send(&bytes, self.last_start);
                    self.last_start = start;
                }
                self.encoded.extend_from_slice(data);
            } else if has_time {
                self.send(data, start);
            }
        }
    }

    /// `Get_FORMAT_WaveFormatEx_Data` : capacités d'un type audio, `None`
    /// sans données de capacités (l'énumération s'arrête alors).
    fn audio_caps(mt: &Mt, caps: Option<&[u8]>) -> Option<AudioCaps> {
        let caps = caps.filter(|c| c.len() >= size_of::<AUDIO_STREAM_CONFIG_CAPS>())?;
        if mt.format.is_empty() {
            return None;
        }
        // SAFETY: tampon d'au moins une structure (taille vérifiée).
        let a = unsafe { std::ptr::read_unaligned(caps.as_ptr() as *const AUDIO_STREAM_CONFIG_CAPS) };
        let format = match mt.format.get(14..16).map(|b| u16::from_le_bytes([b[0], b[1]])) {
            Some(16) => AudioFormat::Wave16bit,
            Some(32) => AudioFormat::WaveFloat,
            _ => AudioFormat::Any,
        };
        Some(AudioCaps {
            min_channels: a.MinimumChannels as i32,
            max_channels: a.MaximumChannels as i32,
            channels_granularity: a.ChannelsGranularity as i32,
            min_rate: a.MinimumSampleFrequency as i32,
            max_rate: a.MaximumSampleFrequency as i32,
            rate_granularity: a.SampleFrequencyGranularity as i32,
            format,
        })
    }

    /// `GetClosestAudioMediaType`
    fn closest_audio_media_type(filter: &IBaseFilter, config: &AudioConfig) -> Result<Mt, String> {
        let pin = capture_pin(filter, &MEDIATYPE_Audio).ok_or("GetClosestAudioMediaType: Could not get pin")?;
        let caps = pin_caps(&pin).ok_or("GetClosestAudioMediaType: Could not enumerate caps")?;
        let mut best: Option<(i32, Mt)> = None;
        for (mt, data) in &caps {
            if mt.get().formattype != FORMAT_WaveFormatEx {
                continue;
            }
            let mut copy = Mt::from_raw(mt.get());
            let Some(info) = audio_caps(&copy, data.as_deref()) else { break };
            if config.format != AudioFormat::Any && config.format != info.format {
                continue;
            }
            let (r, c) = super::audio_rating(config.sample_rate, config.channels, &info);
            let total = r + c;
            if best.as_ref().is_none_or(|(b, _)| *b > total) {
                if c == 0 {
                    let bits = u32::from(copy.wave_u16(14).unwrap_or(0));
                    let ch = super::clamp_to_granularity(config.channels, info.min_channels, info.channels_granularity)
                        as u16;
                    copy.set_wave(2, &ch.to_le_bytes());
                    copy.set_wave(12, &((bits * u32::from(ch) / 8) as u16).to_le_bytes());
                }
                if r == 0 {
                    let rate = super::clamp_to_granularity(config.sample_rate, info.min_rate, info.rate_granularity);
                    copy.set_wave(4, &(rate as u32).to_le_bytes());
                }
                let align = u32::from(copy.wave_u16(12).unwrap_or(0));
                let rate = copy.wave_u32(4).unwrap_or(0);
                copy.set_wave(8, &rate.wrapping_mul(align).to_le_bytes());
                best = Some((total, copy));
                if total == 0 {
                    break;
                }
            }
        }
        best.map(|(_, m)| m).ok_or_else(|| "Could not get closest audio media type".into())
    }

    /// `SetupExceptionAudioCapture` : premier type de la broche, s'il est
    /// `FORMAT_WaveFormatEx`.
    fn first_wave_type(pin: &IPin) -> Option<Mt> {
        // SAFETY: énumération des types de la broche.
        let types = unsafe { pin.EnumMediaTypes() }.ok()?;
        // SAFETY: remise à zéro de l'énumérateur.
        let _ = unsafe { types.Reset() };
        let mut mt = [std::ptr::null_mut()];
        // SAFETY: tableau d'un élément.
        if unsafe { types.Next(&mut mt, None) } != windows::Win32::Foundation::S_OK || mt[0].is_null() {
            return None;
        }
        let owned = MediaType(mt[0]);
        (owned.get().formattype == FORMAT_WaveFormatEx).then(|| Mt::from_raw(owned.get()))
    }

    // ------------------------------------------------------------------
    // Graphe (`HDevice`).

    fn pin_named(filter: &IBaseFilter, dir: PIN_DIRECTION, name: Option<&str>) -> Option<IPin> {
        pins(filter).into_iter().find(|p| {
            if !is_direction(p, dir) {
                return false;
            }
            let Some(name) = name else { return true };
            let mut info = PIN_INFO::default();
            // SAFETY: structure de sortie ; le filtre retenu est relâché.
            if unsafe { p.QueryPinInfo(&mut info) }.is_err() {
                return false;
            }
            // SAFETY: référence ajoutée par QueryPinInfo.
            unsafe { ManuallyDrop::drop(&mut info.pFilter) };
            let len = info.achName.iter().position(|&c| c == 0).unwrap_or(info.achName.len());
            String::from_utf16_lossy(&info.achName[..len]) == name
        })
    }

    /// `REGPINMEDIUM`
    #[repr(C)]
    #[derive(Clone, Copy, PartialEq, Eq)]
    struct Medium {
        cls: GUID,
        dw1: u32,
        dw2: u32,
    }

    /// `GetPinMedium`
    fn pin_medium(pin: &IPin) -> Option<Medium> {
        let ks: IKsPin = pin.cast().ok()?;
        // SAFETY: liste COM rendue par la broche, libérée à la fin.
        unsafe {
            let items = ks.KsQueryMediums().ok()?;
            if items.is_null() {
                return None;
            }
            let count = (*items).Count as usize;
            let first = (items as *const u8).add(size_of::<KSMULTIPLE_ITEM>()) as *const Medium;
            let found = (0..count)
                .map(|i| std::ptr::read_unaligned(first.add(i)))
                .find(|m| m.cls != GUID::zeroed() && m.cls != KSMEDIUMSETID_STANDARD);
            CoTaskMemFree(Some(items as *const c_void));
            found
        }
    }

    /// `GetFilterByMedium`
    fn filter_by_medium(category: &GUID, medium: Medium) -> Option<IBaseFilter> {
        // SAFETY: énumérateur système de DirectShow.
        let e: ICreateDevEnum =
            unsafe { CoCreateInstance(&CLSID_SystemDeviceEnum, None, CLSCTX_INPROC_SERVER) }.ok()?;
        let mut monikers: Option<IEnumMoniker> = None;
        // SAFETY: énumérateur de sortie.
        if unsafe { e.CreateClassEnumerator(category, &mut monikers, 0) }.is_err() {
            return None;
        }
        let monikers = monikers?;
        loop {
            let mut m: [Option<IMoniker>; 1] = [None];
            // SAFETY: tableau d'un élément.
            if unsafe { monikers.Next(&mut m, None) } != windows::Win32::Foundation::S_OK {
                return None;
            }
            let m = m[0].take()?;
            // SAFETY: liaison du moniker à son filtre.
            if let Ok(f) = unsafe { m.BindToObject::<_, _, IBaseFilter>(None, None) }
                && pins(&f).iter().any(|p| pin_medium(p) == Some(medium))
            {
                return Some(f);
            }
        }
    }

    fn connected(pin: &IPin) -> bool {
        // SAFETY: simple requête.
        unsafe { pin.ConnectedTo() }.is_ok()
    }

    /// `DirectConnectFilters`
    fn direct_connect(graph: &IGraphBuilder, out: &IBaseFilter, inp: &IBaseFilter) -> bool {
        let mut ok = false;
        for p in pins(out).iter().filter(|p| is_direction(p, PINDIR_OUTPUT) && !connected(p)) {
            for q in pins(inp).iter().filter(|q| is_direction(q, PINDIR_INPUT) && !connected(q)) {
                // SAFETY: connexion directe de deux broches du graphe.
                if unsafe { graph.ConnectDirect(p, q, None) } == Ok(()) {
                    ok = true;
                    break;
                }
            }
        }
        ok
    }

    /// Type de média d'une broche du démultiplexeur (`MediaType` à zéro,
    /// compression temporelle).
    fn demux_mt(major: GUID, sub: GUID, formattype: GUID, format: Vec<u8>) -> Mt {
        Mt { major, sub, temporal: BOOL(1), formattype, format, ..Mt::default() }
    }

    /// `CreateDemuxVideoPin` / `CreateDemuxAudioPin` : la broche de sortie
    /// créée sur le démultiplexeur.
    fn create_demux_pin(demuxer: &IBaseFilter, mt: &Mt, name: &str, what: &str) -> bool {
        use windows::Win32::Media::DirectShow::IMpeg2Demultiplexer;
        let Ok(d) = demuxer.cast::<IMpeg2Demultiplexer>() else {
            log::warn!("CreateDemux{what}Pin: Failed to get IMpeg2Demultiplexer from filter");
            return false;
        };
        let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let view = mt.view();
        // SAFETY: type et nom empruntés le temps de l'appel.
        match unsafe { d.CreateOutputPin(&view, PCWSTR(wide.as_ptr())) } {
            Ok(_) => true,
            Err(e) => {
                log::warn!(
                    "CreateDemux{what}Pin: Failed to create {} pin on demuxer ({:#x})",
                    what.to_lowercase(),
                    e.code().0
                );
                false
            }
        }
    }

    /// Fin de `CreateFilters` (le démultiplexeur) puis `CreateDemuxVideoPin`
    /// et `CreateDemuxAudioPin` ; avec le type de la broche vidéo.
    fn demuxer_with_pins(info: &EncodedDevice) -> Option<(IBaseFilter, Mt)> {
        use windows::Win32::Media::MediaFoundation::{
            CLSID_MPEG2Demultiplexer, MEDIASUBTYPE_DVM, MEDIASUBTYPE_H264, MEDIASUBTYPE_MPEG1AudioPayload,
            MEDIASUBTYPE_RAW_AAC1,
        };
        // SAFETY: création du démultiplexeur MPEG-2 du système.
        let demuxer: IBaseFilter =
            match unsafe { CoCreateInstance(&CLSID_MPEG2Demultiplexer, None, CLSCTX_INPROC_SERVER) } {
                Ok(d) => d,
                Err(e) => {
                    log::warn!("Encoded Device: Failed to create demuxer ({:#x})", e.code().0);
                    return None;
                }
            };
        let Some(vformat) = super::demux_video_format(info) else {
            log::warn!("CreateDemuxVideoPin: Invalid video format");
            return None;
        };
        let video_mt = demux_mt(MEDIATYPE_Video, MEDIASUBTYPE_H264, FORMAT_VideoInfo, vformat);
        if !create_demux_pin(&demuxer, &video_mt, DEMUX_VIDEO_PIN, "Video") {
            return None;
        }
        let Some(aformat) = super::demux_audio_format(info) else {
            log::warn!("CreateDemuxAudioPin: Invalid audio format");
            return None;
        };
        let audio_sub = match info.audio_format {
            AudioFormat::Aac => MEDIASUBTYPE_RAW_AAC1,
            AudioFormat::Ac3 => MEDIASUBTYPE_DVM,
            _ => MEDIASUBTYPE_MPEG1AudioPayload,
        };
        let audio_mt = demux_mt(MEDIATYPE_Audio, audio_sub, FORMAT_WaveFormatEx, aformat);
        if !create_demux_pin(&demuxer, &audio_mt, DEMUX_AUDIO_PIN, "Audio") {
            return None;
        }
        Some((demuxer, video_mt))
    }

    /// Le démultiplexeur de Windows, sans carte : broches créées avec nos
    /// types, nommées, et leurs PID acceptés.
    #[cfg(test)]
    #[test]
    fn demultiplexeur_mpeg2() {
        // SAFETY: COM pour ce fil de test.
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        for info in [super::HD_PVR1, super::HD_PVR2, super::ROXIO, super::HD_PVR_ROCKET, super::AV_LGP] {
            let (demuxer, video_mt) = demuxer_with_pins(&info).expect("démultiplexeur");
            assert_eq!(video_mt.format.len(), 88);
            let v = pin_named(&demuxer, PINDIR_OUTPUT, Some(DEMUX_VIDEO_PIN)).expect("broche vidéo");
            let a = pin_named(&demuxer, PINDIR_OUTPUT, Some(DEMUX_AUDIO_PIN)).expect("broche son");
            // Le type proposé par chaque broche est le nôtre.
            let first = |p: &IPin| {
                // SAFETY: énumération des types de la broche.
                let e = unsafe { p.EnumMediaTypes() }.unwrap();
                let mut t = [std::ptr::null_mut(); 1];
                // SAFETY: un type rendu, libéré par MediaType.
                assert_eq!(unsafe { e.Next(&mut t, None) }, windows::Win32::Foundation::S_OK);
                Mt::from_raw(MediaType(t[0]).get())
            };
            let got = first(&v);
            assert_eq!((got.major, got.sub, got.format), (video_mt.major, video_mt.sub, video_mt.format.clone()));
            let got = first(&a);
            assert_eq!(got.major, MEDIATYPE_Audio);
            assert_eq!(got.format, super::demux_audio_format(&info).unwrap());
            assert!(HDevice::map_packet_ids(&demuxer, info.video_pid, info.audio_pid));
        }
        // SAFETY: fin de COM pour ce fil.
        unsafe { CoUninitialize() };
    }

    /// `MapPinToPacketID` : le flux élémentaire de ce PID sur la broche.
    fn map_pin_to_packet_id(pin: &IPin, pid: u32) -> windows::core::Result<()> {
        use windows::Win32::Media::DirectShow::{IMPEG2PIDMap, MEDIA_ELEMENTARY_STREAM};
        let map: IMPEG2PIDMap = pin.cast()?;
        // SAFETY: un PID lu pendant l'appel.
        unsafe { map.MapPID(1, &pid, MEDIA_ELEMENTARY_STREAM) }
    }

    /// `SetRocketEnabled`
    fn set_rocket_enabled(encoder: &IBaseFilter, enable: bool) -> bool {
        let Ok(set) = encoder.cast::<IKsPropertySet>() else { return false };
        let (inst, prop) = super::rocket_property(enable);
        // SAFETY: instance et propriété locales, de leur taille.
        unsafe { set.Set(&ROCKET_ENCODER, ROCKET_ENABLE_ID, inst.as_ptr().cast(), 8, prop.as_ptr().cast(), 28) }.is_ok()
    }

    struct HDevice {
        graph: IGraphBuilder,
        builder: ICaptureGraphBuilder2,
        control: IMediaControl,
        video_filter: Option<IBaseFilter>,
        video_capture: Option<IBaseFilter>,
        media: Mt,
        config: VideoConfig,
        recv: Option<Arc<Mutex<Recv>>>,
        audio_filter: Option<IBaseFilter>,
        audio_capture: Option<IBaseFilter>,
        audio_output: Option<IBaseFilter>,
        audio_media: Mt,
        audio_config: AudioConfig,
        active: bool,
        /// `reactivatePending`, remis à faux à chaque graphe.
        pending: Arc<AtomicBool>,
        /// `encodedDevice` : la vidéo sort du démultiplexeur.
        encoded: bool,
        /// `rocketEncoder` (IT9910), éteint à la destruction.
        rocket: Option<IBaseFilter>,
    }

    impl HDevice {
        /// `CreateGraph` (`CreateFilterGraph`).
        fn create() -> windows::core::Result<Self> {
            // SAFETY: créations COM du gestionnaire de graphe et de son assistant.
            unsafe {
                let graph: IGraphBuilder = CoCreateInstance(&CLSID_FilterGraph, None, CLSCTX_INPROC_SERVER)?;
                let builder: ICaptureGraphBuilder2 =
                    CoCreateInstance(&CLSID_CaptureGraphBuilder2, None, CLSCTX_INPROC_SERVER)?;
                builder.SetFiltergraph(&graph)?;
                let control: IMediaControl = graph.cast()?;
                Ok(Self {
                    graph,
                    builder,
                    control,
                    video_filter: None,
                    video_capture: None,
                    media: Mt::default(),
                    config: VideoConfig::default(),
                    recv: None,
                    audio_filter: None,
                    audio_capture: None,
                    audio_output: None,
                    audio_media: Mt::default(),
                    audio_config: AudioConfig::default(),
                    active: false,
                    pending: Arc::new(AtomicBool::new(false)),
                    encoded: false,
                    rocket: None,
                })
            }
        }

        /// `GetDeviceFilter` : même nom (s'il est donné), le même chemin
        /// arrête la recherche, sinon le dernier de ce nom.
        fn device_filter(category: &GUID, name: &str, path: &str) -> Option<IBaseFilter> {
            let mut found = None;
            for (f, n, p) in devices(category) {
                if !name.is_empty() && n != name {
                    continue;
                }
                found = Some(f);
                if p == path {
                    break;
                }
            }
            found
        }

        /// `GetClosestVideoMediaType`
        fn closest_media_type(&mut self, filter: &IBaseFilter) -> Result<(), String> {
            let pin = capture_pin(filter, &MEDIATYPE_Video).ok_or("GetClosestVideoMediaType: Could not get pin")?;
            let caps = pin_caps(&pin).ok_or("GetClosestVideoMediaType: Could not enumerate caps")?;
            let mut best: Option<i64> = None;
            for cap in &caps {
                if cap.0.get().formattype != FORMAT_VideoInfo {
                    continue;
                }
                let Some(info) = video_cap(cap) else { continue };
                let Some((x, y, f, fmt)) = super::closest_rating(&self.config, &info) else { continue };
                let total = f + i64::from(y) + i64::from(x) + fmt;
                if best.is_none_or(|b| b > total) {
                    let mut mt = Mt::from_raw(cap.0.get());
                    if x == 0 {
                        mt.set_size(
                            Some(super::clamp_to_granularity(self.config.cx, info.min_cx, info.granularity_cx)),
                            None,
                        );
                    }
                    if y == 0 {
                        let cy = super::clamp_to_granularity(self.config.cy_abs, info.min_cy, info.granularity_cy);
                        mt.set_size(None, Some(if self.config.cy_flip { -cy } else { cy }));
                    }
                    // Assez proche : corrige le réglage 29,97 i/s du GV-USB2.
                    if f == 0 && (mt.avg_time_per_frame() - self.config.frame_interval).abs() > 1 {
                        mt.set_avg_time_per_frame(self.config.frame_interval);
                    }
                    best = Some(total);
                    self.media = mt;
                    if total == 0 {
                        break;
                    }
                }
            }
            if best.is_some() { Ok(()) } else { Err("Could not get closest video media type".into()) }
        }

        /// `SetVideoConfig` puis `SetupVideoCapture`.
        fn set_video_config(
            &mut self,
            config: VideoConfig,
            callback: &Arc<Mutex<VideoCallback>>,
            reactivate: &Arc<AtomicBool>,
        ) -> Result<(), String> {
            if config.name.is_empty() && config.path.is_empty() {
                return Err("No video device name or path specified".into());
            }
            let filter = Self::device_filter(&CLSID_VideoInputDeviceCategory, &config.name, &config.path)
                .ok_or_else(|| format!("Video device '{}': {} not found", config.name, config.path))?;
            self.pending.store(false, Ordering::Release);
            // `deviceHdrSignal` : signal HDR de la carte, et l'encodeur du
            // 4K60 S+ réglé d'après lui (`SetVendorVideoFormat`).
            let vendor = filter.cast::<IKsPropertySet>().ok();
            let hdr = vendor.as_ref().is_some_and(|s| {
                let hdr = crate::dshow_vendor::imp::is_vendor_video_hdr(s);
                crate::dshow_vendor::imp::set_vendor_video_format(s, hdr);
                hdr
            });
            self.config = config;
            if let Some(info) = super::encoded_device(&self.config.name) {
                return if self.setup_encoded_video_capture(filter, info, hdr, callback, reactivate) {
                    Ok(())
                } else {
                    Err("Encoded Device: setup failed".into())
                };
            }
            let rotatable = self.config.name.contains("StreamCam");
            let Some(pin) = capture_pin(&filter, &MEDIATYPE_Video) else {
                // `SetupExceptionVideoCapture`
                let info = super::exception_device(|n| pin_named(&filter, PINDIR_OUTPUT, Some(n)).is_some());
                if let Some(info) = info
                    && self.setup_encoded_video_capture(filter, info, hdr, callback, reactivate)
                {
                    return Ok(());
                }
                return Err("Could not get video pin".into());
            };
            let stream: IAMStreamConfig = pin.cast().map_err(|_| "Could not get IAMStreamConfig for device")?;
            if self.config.use_default_config {
                // SAFETY: format par défaut rendu par la broche, libéré par MediaType.
                match unsafe { stream.GetFormat() } {
                    Ok(p) if !p.is_null() => self.media = Mt::from_raw(MediaType(p).get()),
                    Err(e) if e.code() == E_NOTIMPL => {
                        self.media = first_video_info(&pin).ok_or("Couldn't get pin media type")?;
                    }
                    _ => return Err("Could not get default format for video".into()),
                }
                convert_video_settings(&mut self.config, &self.media);
                self.config.format = format::ANY;
                self.config.internal_format = format::ANY;
            }
            self.closest_media_type(&filter)?;
            let view = self.media.view();
            // SAFETY: type de média emprunté le temps de l'appel.
            if let Err(e) = unsafe { stream.SetFormat(&view) }
                && e.code() != E_NOTIMPL
            {
                return Err(format!("Could not set video format ({:#x})", e.code().0));
            }
            let media = self.media.clone();
            convert_video_settings(&mut self.config, &media);
            let sub = match self.config.format {
                format::XRGB => MEDIASUBTYPE_RGB32,
                format::ARGB => MEDIASUBTYPE_ARGB32,
                format::RGB24 => MEDIASUBTYPE_RGB24,
                format::YVYU => MEDIASUBTYPE_YVYU,
                format::YUY2 => MEDIASUBTYPE_YUY2,
                format::UYVY => MEDIASUBTYPE_UYVY,
                _ => self.media.sub,
            };
            let camera = if rotatable { filter.cast::<IAMCameraControl>().ok().map(Camera) } else { None };
            let recv = Arc::new(Mutex::new(Recv {
                config: self.config.clone(),
                activated_format: self.config.format,
                media: self.media.clone(),
                encoded: Vec::new(),
                last_start: 0,
                last_stop: 0,
                camera,
                callback: callback.clone(),
                vendor: vendor.map(Vendor),
                hdr_signal: hdr,
                pending: self.pending.clone(),
                reactivate: reactivate.clone(),
            }));
            let r = recv.clone();
            let capture = CaptureFilter::create(PinCaptureInfo {
                callback: Box::new(move |s| r.lock().unwrap_or_else(|e| e.into_inner()).receive(s)),
                major: self.media.major,
                sub,
            });
            // SAFETY: ajout des deux filtres au graphe.
            unsafe {
                let _ = self.graph.AddFilter(&capture, windows::core::w!("Video Capture Filter"));
                let _ = self.graph.AddFilter(&filter, windows::core::w!("Video Filter"));
            }
            self.recv = Some(recv);
            self.video_capture = Some(capture);
            self.video_filter = Some(filter);
            Ok(())
        }

        /// `SetupEncodedVideoCapture` : barre transversale et encodeur
        /// trouvés par le médium des broches du périphérique, démultiplexeur
        /// MPEG-2 dont les broches H.264 et son reçoivent leurs PID ; notre
        /// filtre reçoit la vidéo du démultiplexeur.
        fn setup_encoded_video_capture(
            &mut self,
            filter: IBaseFilter,
            info: EncodedDevice,
            hdr: bool,
            callback: &Arc<Mutex<VideoCallback>>,
            reactivate: &Arc<AtomicBool>,
        ) -> bool {
            use windows::Win32::Media::KernelStreaming::KSCATEGORY_ENCODER;
            // `CreateFilters`
            let warn = |m: &str| {
                log::warn!("Encoded Device: {m}");
                false
            };
            let Some(input) = pin_named(&filter, PINDIR_INPUT, None) else { return warn("Failed to get input pin") };
            let Some(output) = pin_named(&filter, PINDIR_OUTPUT, None) else {
                return warn("Failed to get output pin");
            };
            let Some(in_medium) = pin_medium(&input) else { return warn("Failed to get input pin medium") };
            let out_medium = pin_medium(&output);
            let Some(crossbar) = filter_by_medium(&AM_KSCATEGORY_CROSSBAR, in_medium) else {
                return warn("Failed to get crossbar filter");
            };
            // Certains n'ont pas de filtre d'encodeur.
            let encoder = out_medium.and_then(|m| filter_by_medium(&KSCATEGORY_ENCODER, m));
            let Some((demuxer, video_mt)) = demuxer_with_pins(&info) else { return false };
            self.config.cx = info.width;
            self.config.cy_abs = info.height.abs();
            self.config.cy_flip = info.height < 0;
            self.config.frame_interval = info.frame_interval;
            self.config.format = info.video_format;
            self.config.internal_format = info.video_format;
            let recv = Arc::new(Mutex::new(Recv {
                config: self.config.clone(),
                activated_format: self.config.format,
                media: video_mt.clone(),
                encoded: Vec::new(),
                last_start: 0,
                last_stop: 0,
                camera: None,
                callback: callback.clone(),
                // `Receive` interroge le filtre vidéo, ici le démultiplexeur.
                vendor: demuxer.cast::<IKsPropertySet>().ok().map(Vendor),
                hdr_signal: hdr,
                pending: self.pending.clone(),
                reactivate: reactivate.clone(),
            }));
            let r = recv.clone();
            let capture = CaptureFilter::create(PinCaptureInfo {
                callback: Box::new(move |s| r.lock().unwrap_or_else(|e| e.into_inner()).receive(s)),
                major: video_mt.major,
                sub: video_mt.sub,
            });
            self.recv = Some(recv);
            self.video_capture = Some(capture.clone());
            self.video_filter = Some(demuxer.clone());
            if let Some(enc) = &encoder
                && self.config.name.contains("IT9910")
            {
                self.rocket = Some(enc.clone());
                if !set_rocket_enabled(enc, true) {
                    return false;
                }
            }
            // SAFETY: ajout des filtres au graphe.
            unsafe {
                let _ = self.graph.AddFilter(&crossbar, windows::core::w!("Crossbar"));
                let _ = self.graph.AddFilter(&filter, windows::core::w!("Device"));
                let _ = self.graph.AddFilter(&demuxer, windows::core::w!("Demuxer"));
                let _ = self.graph.AddFilter(&capture, windows::core::w!("Capture Filter"));
                if let Some(enc) = &encoder {
                    let _ = self.graph.AddFilter(enc, windows::core::w!("Encoder"));
                }
            }
            let success = self.connect_encoded_filters(&filter, &crossbar, encoder.as_ref(), &demuxer)
                && Self::map_packet_ids(&demuxer, info.video_pid, info.audio_pid);
            self.encoded = success;
            success
        }

        /// `ConnectEncodedFilters`
        fn connect_encoded_filters(
            &self,
            filter: &IBaseFilter,
            crossbar: &IBaseFilter,
            encoder: Option<&IBaseFilter>,
            demuxer: &IBaseFilter,
        ) -> bool {
            let warn = |m: &str| {
                log::warn!("Encoded Device: {m}");
                false
            };
            if !direct_connect(&self.graph, crossbar, filter) {
                return warn("Failed to connect crossbar to device");
            }
            match encoder {
                Some(enc) => {
                    if !direct_connect(&self.graph, filter, enc) {
                        return warn("Failed to connect device to encoder");
                    }
                    if !direct_connect(&self.graph, enc, demuxer) {
                        return warn("Failed to connect encoder to demuxer");
                    }
                }
                None => {
                    if !direct_connect(&self.graph, filter, demuxer) {
                        return warn("Failed to connect device to demuxer");
                    }
                }
            }
            true
        }

        /// `MapPacketIDs`
        fn map_packet_ids(demuxer: &IBaseFilter, video: u32, audio: u32) -> bool {
            let Some(vpin) = pin_named(demuxer, PINDIR_OUTPUT, Some(DEMUX_VIDEO_PIN)) else {
                log::warn!("Encoded Device: Could not get video pin from demuxer");
                return false;
            };
            let Some(apin) = pin_named(demuxer, PINDIR_OUTPUT, Some(DEMUX_AUDIO_PIN)) else {
                log::warn!("Encoded Device: Could not get audio pin from demuxer");
                return false;
            };
            if let Err(e) = map_pin_to_packet_id(&vpin, video) {
                log::warn!("Encoded Device: Failed to map demuxer video pin packet ID ({:#x})", e.code().0);
                return false;
            }
            if let Err(e) = map_pin_to_packet_id(&apin, audio) {
                log::warn!("Encoded Device: Failed to map demuxer audio pin packet ID ({:#x})", e.code().0);
                return false;
            }
            true
        }

        /// `FindCrossbar` : l'interface trouvée par l'assistant, sinon le
        /// filtre de crossbar dont une broche a le médium de l'entrée.
        fn find_crossbar(&self, filter: &IBaseFilter) -> Option<IBaseFilter> {
            let mut p: *mut c_void = std::ptr::null_mut();
            // SAFETY: recherche d'IAMCrossbar en amont du filtre.
            if unsafe { self.builder.FindInterface(None, None, filter, &IAMCrossbar::IID, &mut p) }.is_ok()
                && !p.is_null()
            {
                // SAFETY: interface rendue avec une référence.
                let xbar = unsafe { IAMCrossbar::from_raw(p) };
                return xbar.cast().ok();
            }
            let input = pin_named(filter, PINDIR_INPUT, None)?;
            let medium = pin_medium(&input)?;
            let xbar = filter_by_medium(&AM_KSCATEGORY_CROSSBAR, medium)?;
            // SAFETY: ajout du crossbar au graphe.
            let _ = unsafe { self.graph.AddFilter(&xbar, windows::core::w!("Crossbar Filter")) };
            Some(xbar)
        }

        /// `ConnectPins` (barre transversale pour la vidéo d'un périphérique
        /// non encodé seulement).
        fn connect_pins(&self, kind: &GUID, filter: &IBaseFilter, capture: &IBaseFilter) -> bool {
            if !self.encoded
                && *kind == MEDIATYPE_Video
                && let Some(xbar) = self.find_crossbar(filter)
                && !direct_connect(&self.graph, &xbar, filter)
            {
                log::warn!("HDevice::ConnectPins: Failed to connect crossbar");
                return false;
            }
            let Some(out) = capture_pin(filter, kind) else {
                log::error!("HDevice::ConnectPins: Failed to find pin");
                return false;
            };
            let Some(inp) = pin_named(capture, PINDIR_INPUT, None) else {
                log::error!("HDevice::ConnectPins: Failed to find capture pin");
                return false;
            };
            // SAFETY: connexion directe sans type imposé.
            match unsafe { self.graph.ConnectDirect(&out, &inp, None) } {
                Ok(()) => true,
                Err(e) => {
                    log::warn!("HDevice::ConnectPins: failed to connect pins ({:#x})", e.code().0);
                    false
                }
            }
        }

        /// `RenderFilters`
        fn render_filters(&self, kind: &GUID, filter: &IBaseFilter, capture: &IBaseFilter) -> bool {
            // SAFETY: rendu du flux de capture vers le filtre récepteur.
            match unsafe { self.builder.RenderStream(Some(&PIN_CATEGORY_CAPTURE), kind, filter, None, capture) } {
                Ok(()) => true,
                Err(e) => {
                    log::warn!("HDevice::ConnectFilters: RenderStream failed ({:#x})", e.code().0);
                    false
                }
            }
        }

        /// `ConnectFilters`
        fn connect_filters(&self) -> bool {
            let mut success = true;
            if let (Some(filter), Some(capture)) = (&self.video_filter, &self.video_capture) {
                // Mappage tonal matériel pour le format étroit (SDR), pas
                // pour le large (P010, HDR).
                crate::dshow_vendor::imp::set_vendor_tonemapper_usage(filter, self.config.format != format::P010);
                success = self.connect_pins(&MEDIATYPE_Video, filter, capture)
                    || self.render_filters(&MEDIATYPE_Video, filter, capture);
            }
            let target = self.audio_capture.as_ref().or(self.audio_output.as_ref());
            if let (Some(target), Some(filter), true) = (target, &self.audio_filter, success) {
                // Le « Stream Engine » casse si l'on change sa mise en tampon.
                let stream_engine = self.audio_config.use_video_device && self.config.name.contains("Stream Engine");
                if !stream_engine && self.audio_capture.is_some() {
                    let ms = if self.audio_config.buffer != 0 { self.audio_config.buffer } else { 10 };
                    set_audio_buffering(filter, ms);
                }
                success = self.connect_pins(&MEDIATYPE_Audio, filter, target)
                    || self.render_filters(&MEDIATYPE_Audio, filter, target);
            }
            success
        }

        /// `SetAudioConfig`
        fn set_audio_config(
            &mut self,
            config: &mut AudioConfig,
            callback: &Arc<Mutex<AudioCallback>>,
        ) -> Result<(), String> {
            if !config.use_video_device
                && !config.use_separate_audio_filter
                && config.name.is_empty()
                && config.path.is_empty()
            {
                return Err("No audio device name or path specified".into());
            }
            let filter = if config.use_video_device {
                self.video_filter
                    .clone()
                    .ok_or("Tried to use video device's built-in audio, but no video device is present")?
            } else if config.use_separate_audio_filter {
                crate::dshow::imp::device_audio_filter(&self.config.path)
                    .ok_or_else(|| format!("Corresponding audio device for '{}' not found", self.config.path))?
            } else {
                Self::device_filter(&CLSID_AudioInputDeviceCategory, &config.name, &config.path)
                    .ok_or_else(|| format!("Audio device '{}': {} not found", config.name, config.path))?
            };
            self.audio_config = config.clone();
            if config.mode == AudioMode::Capture {
                self.setup_audio_capture(filter, callback)?;
                *config = self.audio_config.clone();
                return Ok(());
            }
            self.setup_audio_output(filter)
        }

        /// `SetupAudioCapture`
        fn setup_audio_capture(
            &mut self,
            filter: IBaseFilter,
            callback: &Arc<Mutex<AudioCallback>>,
        ) -> Result<(), String> {
            let pin = capture_pin(&filter, &MEDIATYPE_Audio).ok_or("Could not get audio pin")?;
            let stream: Option<IAMStreamConfig> = pin.cast().ok();
            if self.audio_config.use_default_config {
                // SAFETY: format par défaut rendu par la broche, libéré par MediaType.
                let default = stream.as_ref().and_then(|s| unsafe { s.GetFormat() }.ok()).filter(|p| !p.is_null());
                match default.map(|p| Mt::from_raw(MediaType(p).get())) {
                    // 24 bits : demandé en 16 bits, à la fréquence et aux
                    // canaux du format par défaut.
                    Some(mt) if mt.wave_u16(14) == Some(24) => {
                        self.audio_config.sample_rate = mt.wave_u32(4).unwrap_or(0) as i32;
                        self.audio_config.channels = i32::from(mt.wave_u16(2).unwrap_or(0));
                        self.audio_config.format = AudioFormat::Wave16bit;
                        self.audio_config.use_default_config = false;
                    }
                    Some(mt) => self.audio_media = mt,
                    None => {
                        self.audio_media = first_wave_type(&pin).ok_or("Could not get default format for audio pin")?;
                    }
                }
            }
            if !self.audio_config.use_default_config {
                self.audio_media = closest_audio_media_type(&filter, &self.audio_config)?;
            }
            if let Some(s) = &stream {
                let view = self.audio_media.view();
                // SAFETY: type de média emprunté le temps de l'appel.
                if let Err(e) = unsafe { s.SetFormat(&view) }
                    && e.code() != E_NOTIMPL
                {
                    return Err("Could not set audio format".into());
                }
            }
            let media = self.audio_media.clone();
            convert_audio_settings(&mut self.audio_config, &media);
            let recv = Arc::new(Mutex::new(AudioRecv {
                config: self.audio_config.clone(),
                media: media.clone(),
                encoded: Vec::new(),
                last_start: 0,
                callback: callback.clone(),
                pending: self.pending.clone(),
            }));
            let capture = CaptureFilter::create(PinCaptureInfo {
                callback: Box::new(move |s| recv.lock().unwrap_or_else(|e| e.into_inner()).receive(s)),
                major: media.major,
                sub: media.sub,
            });
            // SAFETY: ajout des filtres au graphe.
            unsafe {
                let _ = self.graph.AddFilter(&capture, windows::core::w!("Audio Capture Filter"));
                if !self.audio_config.use_video_device {
                    let _ = self.graph.AddFilter(&filter, windows::core::w!("Audio Filter"));
                }
            }
            self.audio_capture = Some(capture);
            self.audio_filter = Some(filter);
            Ok(())
        }

        /// `SetupAudioOutput` : le son part vers DirectSound ou waveOut.
        fn setup_audio_output(&mut self, filter: IBaseFilter) -> Result<(), String> {
            let cls =
                if self.audio_config.mode == AudioMode::WaveOut { CLSID_AUDIO_RENDER } else { CLSID_DSOUND_RENDER };
            // SAFETY: création du filtre de rendu audio système.
            let out: IBaseFilter = unsafe { CoCreateInstance(&cls, None, CLSCTX_INPROC_SERVER) }
                .map_err(|e| format!("Failed to create audio sound output filter ({:#x})", e.code().0))?;
            // SAFETY: ajout des filtres au graphe.
            unsafe {
                let _ = self.graph.AddFilter(&out, windows::core::w!("Audio Output Filter"));
                if !self.audio_config.use_video_device {
                    let _ = self.graph.AddFilter(&filter, windows::core::w!("Audio Filter"));
                }
            }
            self.audio_filter = Some(filter);
            self.audio_output = Some(out);
            Ok(())
        }

        /// `Start`
        fn start(&mut self) -> Outcome {
            if self.rocket.is_some() {
                std::thread::sleep(ROCKET_WAIT);
            }
            // SAFETY: démarrage du graphe.
            match unsafe { self.control.Run() } {
                Ok(()) => {
                    self.active = true;
                    Outcome::Started(self.config.clone())
                }
                Err(e) if e.code() == HRESULT(0x8007001F_u32 as i32) => Outcome::InUse,
                Err(e) => Outcome::Failed(format!("Run failed ({:#x})", e.code().0)),
            }
        }
    }

    impl Drop for HDevice {
        /// `~HDevice` : arrêt puis `DisconnectFilters`.
        fn drop(&mut self) {
            if self.active {
                // SAFETY: arrêt du graphe démarré.
                let _ = unsafe { self.control.Stop() };
                self.active = false;
            }
            // SAFETY: retrait de chaque filtre (l'énumérateur repart du début).
            unsafe {
                if let Ok(e) = self.graph.EnumFilters() {
                    loop {
                        let mut f: [Option<IBaseFilter>; 1] = [None];
                        if e.Next(&mut f, None) != windows::Win32::Foundation::S_OK {
                            break;
                        }
                        let Some(f) = f[0].take() else { break };
                        let _ = self.graph.RemoveFilter(&f);
                        let _ = e.Reset();
                    }
                }
            }
            if let Some(r) = &self.rocket {
                std::thread::sleep(ROCKET_WAIT);
                set_rocket_enabled(r, false);
            }
        }
    }

    /// `SetAudioBuffering` : tampon d'allocation suggéré à la broche audio.
    fn set_audio_buffering(filter: &IBaseFilter, ms: i32) {
        let Some(pin) = capture_pin(filter, &MEDIATYPE_Audio) else { return };
        let Ok(config) = pin.cast::<IAMStreamConfig>() else { return };
        let Ok(neg) = pin.cast::<IAMBufferNegotiation>() else { return };
        // SAFETY: format courant rendu par la broche, libéré par MediaType.
        let Ok(p) = (unsafe { config.GetFormat() }) else { return };
        if p.is_null() {
            return;
        }
        let mt = Mt::from_raw(MediaType(p).get());
        if mt.formattype != FORMAT_WaveFormatEx || mt.format.len() != WAVEFORMATEX_SIZE {
            return;
        }
        let avg = mt.wave_u32(8).unwrap_or(0) as i32;
        let props =
            ALLOCATOR_PROPERTIES { cBuffers: -1, cbBuffer: avg.wrapping_mul(ms) / 1000, cbAlign: -1, cbPrefix: -1 };
        // SAFETY: structure lue par la broche pendant l'appel.
        if let Err(e) = unsafe { neg.SuggestAllocatorProperties(&props) } {
            log::warn!("Could not set allocator properties on audio capture pin ({:#x})", e.code().0);
        }
    }

    /// `GetPinMediaType` : premier type `FORMAT_VideoInfo` de la broche.
    fn first_video_info(pin: &IPin) -> Option<Mt> {
        // SAFETY: énumération des types de la broche.
        let types = unsafe { pin.EnumMediaTypes() }.ok()?;
        loop {
            let mut mt = [std::ptr::null_mut()];
            // SAFETY: tableau d'un élément.
            if unsafe { types.Next(&mut mt, None) } != windows::Win32::Foundation::S_OK || mt[0].is_null() {
                return None;
            }
            let owned = MediaType(mt[0]);
            if owned.get().formattype == FORMAT_VideoInfo {
                return Some(Mt::from_raw(owned.get()));
            }
        }
    }

    // ------------------------------------------------------------------
    // Fil (`DShowThread`, `DShowLoop`).

    pub(crate) enum Action {
        Activate(Configure),
        Deactivate,
        Dialog(Dialog),
        Shutdown,
    }

    /// `OpenPropertyPages` : la fenêtre de pages du pilote (modale, sur ce
    /// fil, comme dans OBS).
    pub(crate) fn open_property_pages(obj: &windows::core::IUnknown) {
        use windows::Win32::System::Ole::{ISpecifyPropertyPages, OleCreatePropertyFrame};
        let Ok(pages) = obj.cast::<ISpecifyPropertyPages>() else { return };
        // SAFETY: liste de pages rendue par le filtre, libérée ensuite.
        let Ok(ca) = (unsafe { pages.GetPages() }) else { return };
        if ca.cElems > 0 {
            let objects = [Some(obj.clone())];
            // SAFETY: un objet et ses pages, fenêtre sans propriétaire.
            let _ = unsafe {
                OleCreatePropertyFrame(
                    windows::Win32::Foundation::HWND::default(),
                    0,
                    0,
                    PCWSTR::null(),
                    1,
                    objects.as_ptr(),
                    ca.cElems,
                    ca.pElems,
                    0,
                    None,
                    None,
                )
            };
            // SAFETY: tableau alloué par GetPages.
            unsafe { CoTaskMemFree(Some(ca.pElems as *const c_void)) };
        }
    }

    /// `Device::OpenDialog`
    fn open_dialog(device: Option<&HDevice>, dialog: Dialog) {
        let filter = device.and_then(|d| d.video_filter.as_ref());
        let obj: Option<windows::core::IUnknown> = match dialog {
            Dialog::Video => filter.and_then(|f| f.cast().ok()),
            Dialog::Crossbar => {
                let (Some(d), Some(f)) = (device, filter) else {
                    log::warn!("Failed to find crossbar");
                    return;
                };
                let mut p: *mut c_void = std::ptr::null_mut();
                // SAFETY: recherche d'IAMCrossbar en amont du filtre vidéo.
                if let Err(e) = unsafe { d.builder.FindInterface(None, None, f, &IAMCrossbar::IID, &mut p) } {
                    log::warn!("Failed to find crossbar ({:#x})", e.code().0);
                    return;
                }
                // SAFETY: interface rendue avec une référence (ou nulle).
                (!p.is_null()).then(|| unsafe { windows::core::IUnknown::from_raw(p) })
            }
        };
        let Some(obj) = obj else {
            log::warn!("Could not find filter to open dialog type: {dialog:?}");
            return;
        };
        open_property_pages(&obj);
    }

    struct Semaphore(HANDLE);
    // SAFETY: poignée de sémaphore Win32, utilisable de tout fil.
    unsafe impl Send for Semaphore {}
    // SAFETY: idem.
    unsafe impl Sync for Semaphore {}

    impl Drop for Semaphore {
        fn drop(&mut self) {
            // SAFETY: poignée créée par CreateSemaphoreW.
            unsafe { CloseHandle(self.0) };
        }
    }

    pub(crate) struct Inner {
        actions: Mutex<VecDeque<Action>>,
        semaphore: Semaphore,
        pub(crate) outcome: Mutex<Option<Outcome>>,
        pub(crate) done: AtomicU64,
        callback: Arc<Mutex<VideoCallback>>,
        audio_callback: Arc<Mutex<AudioCallback>>,
        /// `DShowInput::audioConfig`, gardé d'une activation à l'autre.
        pub(crate) audio: Mutex<AudioConfig>,
        /// `obs_source_audio_active`
        pub(crate) audio_active: AtomicBool,
        /// `obs_source_async_unbuffered`
        pub(crate) unbuffered: AtomicBool,
        /// Réactivation demandée par le fil de diffusion.
        pub(crate) reactivate: Arc<AtomicBool>,
    }

    impl Inner {
        pub(crate) fn queue(&self, a: Action) {
            self.actions.lock().unwrap_or_else(|e| e.into_inner()).push_back(a);
            // SAFETY: sémaphore valide tant que `Inner` vit.
            unsafe { ReleaseSemaphore(self.semaphore.0, 1, std::ptr::null_mut()) };
        }

        pub(crate) fn shutdown(&self) {
            {
                let mut q = self.actions.lock().unwrap_or_else(|e| e.into_inner());
                q.clear();
                q.push_back(Action::Shutdown);
            }
            // SAFETY: sémaphore valide.
            unsafe { ReleaseSemaphore(self.semaphore.0, 1, std::ptr::null_mut()) };
        }

        fn set(&self, o: Outcome) {
            *self.outcome.lock().unwrap_or_else(|e| e.into_inner()) = Some(o);
        }

        fn clear_video(&self) {
            (self.callback.lock().unwrap_or_else(|e| e.into_inner()))(None);
        }

        fn set_audio_active(&self, active: bool) {
            self.audio_active.store(active, Ordering::Release);
        }

        /// `UpdateAudioConfig` : vrai si le son est réglé ou absent.
        fn update_audio_config(&self, d: &mut HDevice, request: AudioRequest) -> bool {
            let (custom, separate, mode, sample_rate) = match request {
                AudioRequest::NoAudio => {
                    self.set_audio_active(false);
                    return true;
                }
                AudioRequest::BadDeviceId => {
                    self.set_audio_active(false);
                    return false;
                }
                AudioRequest::Setup { custom, separate, mode, sample_rate } => (custom, separate, mode, sample_rate),
            };
            let mut a = self.audio.lock().unwrap_or_else(|e| e.into_inner());
            let use_custom = custom.is_some();
            if let Some((name, path)) = custom {
                a.name = name;
                a.path = path;
            }
            a.use_video_device = !use_custom && !separate;
            a.use_separate_audio_filter = separate;
            a.mode = mode;
            a.sample_rate = sample_rate;
            if let Err(e) = d.set_audio_config(&mut a, &self.audio_callback) {
                log::warn!("device.SetAudioConfig failed: {e}");
                self.set_audio_active(false);
                return false;
            }
            self.set_audio_active(true);
            log::info!("\tusing video device audio: {}", if a.use_video_device { "yes" } else { "no" });
            true
        }

        /// `Activate`
        fn activate(&self, device: &mut Option<HDevice>, configure: Configure) {
            // `ResetGraph`
            *device = None;
            let d = match HDevice::create() {
                Ok(d) => device.insert(d),
                Err(e) => {
                    self.set_audio_active(false);
                    self.set(Outcome::Failed(format!("graphe : {:#x}", e.code().0)));
                    self.clear_video();
                    return;
                }
            };
            let list = crate::dshow::imp::video_devices();
            let video_failed = |msg: String| {
                log::warn!("Video configuration failed");
                self.set_audio_active(false);
                self.set(Outcome::Failed(msg));
                self.clear_video();
            };
            let Some(act) = configure(&list) else {
                video_failed("Video configuration failed".into());
                return;
            };
            if let Err(e) = d.set_video_config(act.video, &self.callback, &self.reactivate) {
                log::warn!("device.SetVideoConfig failed: {e}");
                video_failed(e);
                return;
            }
            if d.config.cx == 0 || d.config.cy_abs == 0 {
                video_failed("Frame width or height are zero".into());
                return;
            }
            // `SetupBuffering`
            let buffered = match act.buffering {
                Buffering::Auto => super::is_delayed_device(&d.config),
                b => b == Buffering::On,
            };
            self.unbuffered.store(!buffered, Ordering::Release);
            log::info!("\tbuffering: {}", if buffered { "enabled" } else { "disabled" });
            let audio = act.audio;
            if !self.update_audio_config(d, audio) {
                log::warn!("Audio configuration failed, ignoring audio");
            }
            if !d.connect_filters() {
                self.set(Outcome::Failed("ConnectFilters failed".into()));
                self.clear_video();
                return;
            }
            let o = d.start();
            if !matches!(o, Outcome::Started(_)) {
                self.clear_video();
            }
            self.set(o);
        }
    }

    fn pump_messages() {
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        // SAFETY: file de messages du fil courant.
        while unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
            // SAFETY: message tout juste retiré de la file.
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    pub(crate) fn spawn(callback: VideoCallback, audio: AudioCallback) -> (Arc<Inner>, std::thread::JoinHandle<()>) {
        // SAFETY: sémaphore anonyme, fermé avec `Inner`.
        let sem = unsafe { CreateSemaphoreW(std::ptr::null(), 0, 0x7FFF_FFFF, std::ptr::null()) };
        let inner = Arc::new(Inner {
            actions: Mutex::new(VecDeque::new()),
            semaphore: Semaphore(sem),
            outcome: Mutex::new(None),
            done: AtomicU64::new(0),
            callback: Arc::new(Mutex::new(callback)),
            audio_callback: Arc::new(Mutex::new(audio)),
            audio: Mutex::new(AudioConfig::default()),
            audio_active: AtomicBool::new(true),
            unbuffered: AtomicBool::new(false),
            reactivate: Arc::new(AtomicBool::new(false)),
        });
        let me = inner.clone();
        let thread = std::thread::Builder::new()
            .name("dshow".into())
            .spawn(move || {
                // SAFETY: COM en appartement simple pour ce fil, défait à la fin.
                let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                let mut device: Option<HDevice> = None;
                loop {
                    let handles = [me.semaphore.0];
                    // SAFETY: attente du sémaphore ou d'un message.
                    let ret = unsafe { MsgWaitForMultipleObjects(1, handles.as_ptr(), 0, INFINITE, QS_ALLINPUT) };
                    if ret == WAIT_OBJECT_0 + 1 {
                        pump_messages();
                        continue;
                    } else if ret != WAIT_OBJECT_0 {
                        break;
                    }
                    let action = me.actions.lock().unwrap_or_else(|e| e.into_inner()).pop_front();
                    match action {
                        Some(Action::Activate(c)) => me.activate(&mut device, c),
                        Some(Action::Deactivate) => {
                            device = None;
                            me.set(Outcome::Stopped);
                            me.clear_video();
                        }
                        Some(Action::Dialog(k)) => open_dialog(device.as_ref(), k),
                        Some(Action::Shutdown) => {
                            device = None;
                            break;
                        }
                        None => {}
                    }
                    me.done.fetch_add(1, Ordering::AcqRel);
                }
                drop(device);
                if hr.is_ok() {
                    // SAFETY: équilibre CoInitializeEx.
                    unsafe { CoUninitialize() };
                }
            })
            .expect("fil DirectShow");
        (inner, thread)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dshow::{VideoCap, format};

    /// `dshow-device-defs.hpp`, `CreateDemuxVideoPin`, `CreateDemuxAudioPin`
    /// et `SetRocketEnabled`.
    #[test]
    fn peripheriques_encodes() {
        assert_eq!(encoded_device("AVerMedia C875 Live Gamer Portable"), Some(AV_LGP));
        assert_eq!(encoded_device("Prif Streambox"), Some(AV_LGP));
        assert_eq!(encoded_device("C835"), Some(AV_LGP));
        assert_eq!(encoded_device("IT9910 HD Capture"), Some(HD_PVR_ROCKET));
        assert_eq!(encoded_device("Hauppauge HD PVR Capture Device"), Some(HD_PVR1));
        assert_eq!(encoded_device("Hauppauge HD PVR 2"), None);
        assert_eq!(exception_device(|n| n == "656"), Some(HD_PVR2));
        assert_eq!(exception_device(|n| n == "TS Out"), Some(ROXIO));
        assert_eq!(exception_device(|_| false), None);
        assert_eq!((HD_PVR1.video_pid, HD_PVR1.audio_pid, HD_PVR1.audio_format), (0x1011, 0x1100, AudioFormat::Ac3));
        assert_eq!((ROXIO.audio_pid, HD_PVR_ROCKET.video_pid, AV_LGP.audio_pid), (0x010F, 0x07D1, 69));
        assert_eq!(AV_LGP.frame_interval, 166_833);

        let v = demux_video_format(&HD_PVR2).unwrap();
        let u32_at = |b: &[u8], at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
        assert_eq!(v.len(), 88);
        assert_eq!((u32_at(&v, 0), u32_at(&v, 4), u32_at(&v, 8), u32_at(&v, 12)), (0, 0, 720, 480));
        assert_eq!(i64::from_le_bytes(v[40..48].try_into().unwrap()), 166_833);
        assert_eq!((u32_at(&v, 48), u32_at(&v, 52), u32_at(&v, 56), &v[64..68]), (40, 720, 480, &b"H264"[..]));
        assert!(v[16..40].iter().chain(&v[60..64]).chain(&v[68..]).all(|b| *b == 0));
        let other = EncodedDevice { video_format: crate::dshow::format::MJPEG, ..HD_PVR2 };
        assert_eq!(demux_video_format(&other), None);

        let a = demux_audio_format(&HD_PVR1).unwrap();
        assert_eq!(a, [0x00, 0x20, 2, 0, 0x80, 0xBB, 0, 0, 0, 0, 0, 0, 0, 0, 16, 0, 0, 0]);
        assert_eq!(demux_audio_format(&ROXIO).unwrap()[..2], [0xff, 0]);
        assert_eq!(demux_audio_tag(AudioFormat::Mpga), Some(0x50));
        assert_eq!(demux_audio_format(&EncodedDevice { audio_format: AudioFormat::Wave16bit, ..ROXIO }), None);

        let (inst, prop) = rocket_property(true);
        assert_eq!(inst, [0x01, 0x40, 0x38, 0x38, 0, 0, 0, 0]);
        assert_eq!(u32_at(&prop, 0), 28);
        assert_eq!((u32_at(&prop, 16), u32_at(&prop, 24)), (0x38384001, 1));
        assert_eq!(u32_at(&rocket_property(false).1, 24), 0);
        #[cfg(windows)]
        {
            use windows::Win32::Media::MediaFoundation::VIDEOINFOHEADER;
            assert_eq!(size_of::<VIDEOINFOHEADER>(), 88);
            assert_eq!(std::mem::offset_of!(VIDEOINFOHEADER, AvgTimePerFrame), 40);
            assert_eq!(std::mem::offset_of!(VIDEOINFOHEADER, bmiHeader), 48);
        }
    }

    #[test]
    fn notes_des_formats() {
        assert_eq!(format_rating(format::I420), 0);
        assert_eq!(format_rating(format::P010), 0);
        assert_eq!(format_rating(format::YUY2), 5);
        assert_eq!(format_rating(format::HDYC), 5);
        assert_eq!(format_rating(format::MJPEG), 10);
        assert_eq!(format_rating(format::XRGB), 15);
        assert_eq!(format_rating(format::H264), 15);
        assert_eq!(clamp_to_granularity(645, 160, 8), 645 - (645 - 160) % 8);
        assert_eq!(clamp_to_granularity(640, 160, 8), 640);
    }

    /// `OpenPropertyPages` ouvre la vraie fenêtre de pages d'un filtre
    /// système (renderer audio), fermée ici dès qu'elle paraît.
    #[cfg(windows)]
    #[test]
    fn pages_de_proprietes_d_un_filtre() {
        use windows::Win32::Media::DirectShow::IBaseFilter;
        use windows::Win32::System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
        };
        use windows::Win32::System::Ole::ISpecifyPropertyPages;
        use windows::core::{GUID, Interface};
        use windows_sys::Win32::Foundation::{HWND, LPARAM};
        use windows_sys::Win32::System::Threading::GetCurrentThreadId;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
        };
        // DirectSound, waveOut, puis le rendu vidéo : le premier qui a des pages.
        const CANDIDATES: [u128; 3] = [
            0x79376820_07d0_11cf_a24d_0020afd79767,
            0xe30629d1_27e5_11ce_875d_00608cb78066,
            0x70e102b0_5556_11ce_97c0_00aa0055595a,
        ];
        let (tx, rx) = std::sync::mpsc::channel();
        let t = std::thread::spawn(move || {
            // SAFETY: COM du fil, défait à la fin.
            let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let found = CANDIDATES.iter().find_map(|c| {
                // SAFETY: création d'un filtre système.
                let f: IBaseFilter =
                    unsafe { CoCreateInstance(&GUID::from_u128(*c), None, CLSCTX_INPROC_SERVER) }.ok()?;
                let pages: ISpecifyPropertyPages = f.cast().ok()?;
                // SAFETY: liste rendue par le filtre (laissée au système).
                let n = unsafe { pages.GetPages() }.ok()?.cElems;
                (n > 0).then_some(f)
            });
            // SAFETY: identifiant du fil courant.
            let _ = tx.send(found.is_some().then(|| unsafe { GetCurrentThreadId() }));
            if let Some(f) = found {
                imp::open_property_pages(&f.cast().expect("IUnknown"));
            }
            if hr.is_ok() {
                // SAFETY: équilibre CoInitializeEx.
                unsafe { CoUninitialize() };
            }
        });
        let Some(tid) = rx.recv().expect("fil") else {
            eprintln!("aucun filtre système avec des pages");
            t.join().expect("fil");
            return;
        };
        struct Search {
            tid: u32,
            hwnd: HWND,
        }
        unsafe extern "system" fn each(hwnd: HWND, l: LPARAM) -> windows_sys::core::BOOL {
            // SAFETY: `l` pointe sur la recherche de l'appelant.
            let s = unsafe { &mut *(l as *mut Search) };
            // SAFETY: fenêtre fournie par EnumWindows.
            if unsafe { GetWindowThreadProcessId(hwnd, std::ptr::null_mut()) } == s.tid
                && unsafe { IsWindowVisible(hwnd) } != 0
            {
                s.hwnd = hwnd;
                return 0;
            }
            1
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut s = Search { tid, hwnd: std::ptr::null_mut() };
        while s.hwnd.is_null() && std::time::Instant::now() < deadline {
            // SAFETY: rappel local, recherche vivante pendant l'appel.
            unsafe { EnumWindows(Some(each), &mut s as *mut Search as LPARAM) };
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(!s.hwnd.is_null(), "aucune fenêtre de pages");
        eprintln!("fenêtre de pages ouverte par le fil {tid}");
        // SAFETY: fenêtre du fil de test, fermée comme par « Annuler ».
        unsafe { PostMessageW(s.hwnd, WM_CLOSE, 0, 0) };
        t.join().expect("fil des pages");
    }

    /// `ClosestAudioMTCallback` compte comme l'original, même ses
    /// bizarreries (fréquence égale à une borne : écart non nul).
    #[test]
    fn note_d_une_capacite_audio() {
        let cap = AudioCaps {
            min_channels: 1,
            max_channels: 2,
            channels_granularity: 1,
            min_rate: 8000,
            max_rate: 48000,
            rate_granularity: 1,
            format: AudioFormat::Wave16bit,
        };
        assert_eq!(audio_rating(44100, 3, &cap), (0, 0));
        assert_eq!(audio_rating(96000, 0, &cap), (48000, 1));
        assert_eq!(audio_rating(48000, 2, &cap), (48000, 2));
        assert_eq!(audio_rating(4000, 1, &cap), (4000, 1));
        let wide = AudioCaps { max_channels: 8, ..cap };
        assert_eq!(audio_rating(22050, 2, &wide), (0, -6));
        assert_eq!(AudioMode::from_setting(0), AudioMode::Capture);
        assert_eq!(AudioMode::from_setting(1), AudioMode::DirectSound);
        assert_eq!(AudioMode::from_setting(2), AudioMode::WaveOut);
        assert_eq!(AudioMode::from_setting(7), AudioMode::DirectSound);
        assert!(AudioConfig::default().use_default_config);
        assert!(AudioFormat::Aac.encoded() && !AudioFormat::WaveFloat.encoded());
    }

    /// `SetupBuffering` : réglage, et détection des périphériques lents.
    #[test]
    fn mise_en_tampon() {
        assert_eq!(Buffering::from_setting(0), Buffering::Auto);
        assert_eq!(Buffering::from_setting(1), Buffering::On);
        assert_eq!(Buffering::from_setting(2), Buffering::Off);
        assert_eq!(Buffering::from_setting(5), Buffering::Off);
        let c = |name: &str, format| VideoConfig { name: name.into(), format, ..VideoConfig::default() };
        assert!(is_delayed_device(&c("Cam", crate::dshow::format::H264)));
        assert!(!is_delayed_device(&c("Cam", crate::dshow::format::MJPEG)));
        assert!(is_delayed_device(&c("Elgato Game Capture HD60", crate::dshow::format::YUY2)));
        assert!(is_delayed_device(&c("AVerMedia Stream Engine", crate::dshow::format::NV12)));
        assert!(!is_delayed_device(&c("Elgato 4K Pro", crate::dshow::format::NV12)));
    }

    #[test]
    fn note_d_une_capacite() {
        let cap = VideoCap {
            min_cx: 640,
            max_cx: 1280,
            min_cy: 480,
            max_cy: 720,
            granularity_cx: 1,
            granularity_cy: 1,
            min_interval: 333_333,
            max_interval: 666_666,
            format: format::YUY2,
        };
        let mut c = VideoConfig { cx: 1920, cy_abs: 1080, frame_interval: 166_666, ..VideoConfig::default() };
        assert_eq!(closest_rating(&c, &cap), Some((640, 360, 166_667, 5)));
        c.internal_format = format::NV12;
        assert_eq!(closest_rating(&c, &cap), None);
        c.internal_format = format::YUY2;
        c.cx = 800;
        c.cy_abs = 600;
        c.frame_interval = 400_000;
        assert_eq!(closest_rating(&c, &cap), Some((0, 0, 0, 5)));
    }
}
