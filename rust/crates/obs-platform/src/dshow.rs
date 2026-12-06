//! Périphériques DirectShow (webcams, cartes d'acquisition), comme
//! `libdshowcapture` : `Device::EnumVideoDevices` et `EnumAudioDevices`
//! (`dshowcapture.cpp`, `dshow-enum.cpp`, `dshow-base.cpp`,
//! `dshow-formats.cpp`). Seule la lecture des capacités est portée ici :
//! de quoi remplir la fenêtre « Propriétés » d'un périphérique de capture
//! vidéo.

/// `DShow::VideoFormat`, gardé en entier comme dans les réglages d'OBS
/// (`video_format`).
pub mod format {
    pub const ANY: i64 = 0;
    pub const UNKNOWN: i64 = 1;
    pub const ARGB: i64 = 100;
    pub const XRGB: i64 = 101;
    pub const RGB24: i64 = 102;
    pub const I420: i64 = 200;
    pub const NV12: i64 = 201;
    pub const YV12: i64 = 202;
    pub const Y800: i64 = 203;
    pub const P010: i64 = 204;
    pub const YVYU: i64 = 300;
    pub const YUY2: i64 = 301;
    pub const UYVY: i64 = 302;
    pub const HDYC: i64 = 303;
    pub const MJPEG: i64 = 400;
    pub const H264: i64 = 401;
    pub const HEVC: i64 = 402;
}

/// `DShow::VideoInfo` : une plage de capacités d'une broche vidéo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoCap {
    pub min_cx: i32,
    pub min_cy: i32,
    pub max_cx: i32,
    pub max_cy: i32,
    pub granularity_cx: i32,
    pub granularity_cy: i32,
    pub min_interval: i64,
    pub max_interval: i64,
    pub format: i64,
}

/// `DShow::VideoDevice` (nom, chemin, capacités et son).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VideoDevice {
    pub name: String,
    pub path: String,
    pub caps: Vec<VideoCap>,
    /// Le périphérique a du son : broche audio de capture, ou filtre
    /// audio séparé du même appareil (`audioAttached`).
    pub audio_attached: bool,
    /// Ce son passe par un filtre audio séparé (`separateAudioFilter`).
    pub separate_audio_filter: bool,
}

/// `DevicePathToDeviceInstancePath` : `\\?\usb#vid_x&pid_y#z#{guid}`
/// devient `USB\VID_X&PID_Y\Z` (majuscules, sans la classe finale).
pub fn device_instance_path(device_path: &str) -> Option<String> {
    let up: String = device_path.chars().map(|c| c.to_ascii_uppercase()).collect();
    // Comme l'original, la suite est prise après les 4 premiers
    // caractères, où que soit le jeton trouvé.
    if !up.contains("\\\\?\\") && !up.contains("\\??\\") {
        return None;
    }
    let rest = up.get(4..)?;
    let end = rest.rfind('#')?;
    Some(rest[..end].replace('#', "\\"))
}

/// `IsUncoupledDevice` : fabricants dont la carte expose son audio dans
/// un filtre à part (liste blanche d'OBS).
pub fn is_uncoupled_device(inst: &str) -> bool {
    const VEN: usize = 4;
    let starts = |tok: &str| inst.starts_with(tok) && inst.len() >= tok.len() + VEN;
    const USB: [&str; 19] = [
        "0FD9", "3842", "0B05", "07CA", "048D", "04B4", "0557", "1164", "1532", "1BCF", "1E4E", "1E71", "2040", "2935",
        "298F", "2B77", "32ED", "534D", "EBA4",
    ];
    if starts("USB\\VID_") && USB.contains(&&inst[8..8 + VEN]) {
        return true;
    }
    if starts("PCI\\VEN_") {
        if ["1CD7", "8888", "1461"].contains(&&inst[8..8 + VEN]) {
            return true;
        }
        if let Some(pos) = inst.find("SUBSYS_") {
            let at = pos + "SUBSYS_".len() + VEN;
            if inst.len() >= at + VEN && &inst[at..at + VEN] == "1CFA" {
                return true;
            }
        }
    }
    false
}

/// `MatchFriendlyNames` : noms égaux une fois en minuscules, sans
/// « video » / « hdmi » d'un côté ni « audio » de l'autre.
pub fn match_friendly_names(video: &str, audio: &str) -> bool {
    fn strip(s: &str, words: &[&str]) -> String {
        let mut s: String = s.chars().map(|c| c.to_ascii_lowercase()).collect();
        for w in words {
            while let Some(p) = s.find(w) {
                s.replace_range(p..p + w.len(), "");
            }
        }
        s
    }
    strip(video, &["(video) ", "(video)", "video ", "video", "hdmi", " / multiview"])
        == strip(audio, &["(audio) ", "(audio)", "audio ", "audio"])
}

/// `DShow::AudioDevice` (les capacités ne servent pas aux propriétés).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AudioDevice {
    pub name: String,
    pub path: String,
}

/// `COMMON_ENCODED_INTERVAL` des périphériques encodés (`dshow-device-defs.hpp`).
const ENCODED_INTERVAL: i64 = 10_010_000_000 / 60_000;

/// `EnumEncodedVideo` : 720×480 en H.264, une seule capacité.
fn encoded(name: &str, path: &str) -> VideoDevice {
    VideoDevice {
        name: name.to_owned(),
        path: path.to_owned(),
        audio_attached: true,
        separate_audio_filter: false,
        caps: vec![VideoCap {
            min_cx: 720,
            max_cx: 720,
            min_cy: 480,
            max_cy: 480,
            granularity_cx: 1,
            granularity_cy: 1,
            min_interval: ENCODED_INTERVAL,
            max_interval: ENCODED_INTERVAL,
            format: format::H264,
        }],
    }
}

/// `MAKEFOURCC`
const fn fourcc(s: &[u8; 4]) -> u32 {
    s[0] as u32 | (s[1] as u32) << 8 | (s[2] as u32) << 16 | (s[3] as u32) << 24
}

/// `GetFourCCVFormat`
fn fourcc_format(cc: u32) -> Option<i64> {
    use format::*;
    Some(match cc {
        c if c == fourcc(b"RGB2") || c == fourcc(b"RGB4") => XRGB,
        c if c == fourcc(b"ARGB") => ARGB,
        c if c == fourcc(b"I420") || c == fourcc(b"IYUV") => I420,
        c if c == fourcc(b"YV12") => YV12,
        c if c == fourcc(b"NV12") => NV12,
        c if c == fourcc(b"Y800") => Y800,
        c if c == fourcc(b"P010") => P010,
        c if c == fourcc(b"YVYU") => YVYU,
        c if c == fourcc(b"YUY2") => YUY2,
        c if c == fourcc(b"UYVY") => UYVY,
        c if c == fourcc(b"HDYC") => HDYC,
        c if c == fourcc(b"H264") => H264,
        c if c == fourcc(b"HEVC") => HEVC,
        c if c == fourcc(b"MJPG") => MJPEG,
        _ => return None,
    })
}

/// Sous-type « FOURCC » de DirectShow (`XXXX-0000-0010-8000-00AA00389B71`).
const fn fourcc_guid(s: &[u8; 4]) -> u128 {
    ((fourcc(s) as u128) << 96) | 0x0000_0010_8000_00aa_0038_9b71
}

/// `GetMediaTypeVFormat`, sur les GUID en `u128`. `bi_compression` vaut
/// `None` sans en-tête bitmap.
pub(crate) fn subtype_format(subtype: u128, bi_compression: Option<u32>) -> Option<i64> {
    use format::*;
    const RGB24: u128 = 0xe436eb7d_524f_11ce_9f53_0020af0ba770;
    const RGB32: u128 = 0xe436eb7e_524f_11ce_9f53_0020af0ba770;
    const ARGB32: u128 = 0x773c9ac0_3274_11d0_b724_00aa006c1a01;
    Some(match subtype {
        RGB24 | RGB32 => XRGB,
        ARGB32 => ARGB,
        s if s == fourcc_guid(b"I420") || s == fourcc_guid(b"IYUV") => I420,
        s if s == fourcc_guid(b"YV12") => YV12,
        s if s == fourcc_guid(b"NV12") => NV12,
        s if s == fourcc_guid(b"Y800") => Y800,
        s if s == fourcc_guid(b"P010") => P010,
        s if s == fourcc_guid(b"YVYU") => YVYU,
        s if s == fourcc_guid(b"YUY2") => YUY2,
        s if s == fourcc_guid(b"UYVY") => UYVY,
        s if s == fourcc_guid(b"H264") => H264,
        s if s == fourcc_guid(b"HEVC") => HEVC,
        s if s == fourcc_guid(b"MJPG") => MJPEG,
        _ => return fourcc_format(bi_compression?),
    })
}

/// `EnumVideoDevice` : périphériques à traiter à part d'après leur nom.
fn encoded_by_name(name: &str) -> bool {
    ["C875", "Prif Streambox", "C835", "Hauppauge HD PVR Capture"].iter().any(|n| name.contains(n))
}

/// `SetupVideoCapture` : cartes à flux encodé reconnues à leur nom (AVerMedia
/// C875/C835, Prif Streambox, HD PVR Rocket « IT9910 », HD PVR).
pub(crate) fn encoded_device(name: &str) -> bool {
    ["C875", "Prif Streambox", "C835", "IT9910", "Hauppauge HD PVR Capture"].iter().any(|n| name.contains(n))
}

/// Périphériques de capture vidéo, dans l'ordre de Windows, puis la carte
/// Elgato si son filtre est installé.
pub fn video_devices() -> Vec<VideoDevice> {
    #[cfg(windows)]
    {
        imp::on_com_thread(imp::video_devices)
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Périphériques de capture audio DirectShow.
pub fn audio_devices() -> Vec<AudioDevice> {
    #[cfg(windows)]
    {
        imp::on_com_thread(imp::audio_devices)
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

#[cfg(windows)]
pub(crate) mod imp {
    use super::{AudioDevice, VideoCap, VideoDevice, encoded, encoded_by_name, subtype_format};
    use windows::Win32::Foundation::E_NOTIMPL;
    use windows::Win32::Graphics::Gdi::BITMAPINFOHEADER;
    use windows::Win32::Media::DirectShow::{
        IAMStreamConfig, IBaseFilter, ICreateDevEnum, IPin, PIN_DIRECTION, PIN_INFO, PINDIR_OUTPUT,
        VIDEO_STREAM_CONFIG_CAPS,
    };
    use windows::Win32::Media::KernelStreaming::IKsPropertySet;
    use windows::Win32::Media::MediaFoundation::{
        AM_MEDIA_TYPE, AMPROPSETID_Pin, CLSID_AudioInputDeviceCategory, CLSID_SystemDeviceEnum,
        CLSID_VideoInputDeviceCategory, FORMAT_VideoInfo, FORMAT_VideoInfo2, MEDIATYPE_Audio, MEDIATYPE_Video,
        PIN_CATEGORY_CAPTURE, VIDEOINFOHEADER, VIDEOINFOHEADER2,
    };
    use windows::Win32::System::Com::StructuredStorage::IPropertyBag;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
        CoUninitialize, IEnumMoniker, IMoniker,
    };
    use windows::Win32::System::Variant::{VARIANT, VT_BSTR, VT_I4, VariantClear};
    use windows::core::{GUID, Interface, PCWSTR, w};

    /// `CLSID_ElgatoVideoCaptureFilter` (`IVideoCaptureFilter.h`).
    const CLSID_ELGATO: GUID = GUID::from_u128(0x39f50f4c_99e1_464a_b6f9_d605b4fb5918);
    /// `AMPROPERTY_PIN_CATEGORY`
    const AMPROPERTY_PIN_CATEGORY: u32 = 0;

    /// DirectShow dans son propre fil, en appartement simple comme le fil
    /// de l'interface d'OBS : l'appelant n'a pas à se soucier de COM.
    pub fn on_com_thread<T: Send + 'static>(f: fn() -> Vec<T>) -> Vec<T> {
        std::thread::spawn(move || {
            // SAFETY: initialisation COM du fil créé juste avant, défaite à la fin.
            let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let out = f();
            if hr.is_ok() {
                // SAFETY: équilibre le CoInitializeEx réussi de ce fil.
                unsafe { CoUninitialize() };
            }
            out
        })
        .join()
        .unwrap_or_default()
    }

    /// Type de média rendu par DirectShow, libéré comme `DeleteMediaType`.
    pub(crate) struct MediaType(pub(crate) *mut AM_MEDIA_TYPE);

    impl MediaType {
        pub(crate) fn get(&self) -> &AM_MEDIA_TYPE {
            // SAFETY: pointeur non nul rendu par GetStreamCaps ou Next.
            unsafe { &*self.0 }
        }

        /// `GetBitmapInfoHeader`
        fn bitmap(&self) -> Option<&BITMAPINFOHEADER> {
            let mt = self.get();
            if mt.pbFormat.is_null() {
                return None;
            }
            if mt.formattype == FORMAT_VideoInfo && mt.cbFormat as usize >= size_of::<VIDEOINFOHEADER>() {
                // SAFETY: format VIDEOINFOHEADER de taille suffisante.
                Some(unsafe { &(*(mt.pbFormat as *const VIDEOINFOHEADER)).bmiHeader })
            } else if mt.formattype == FORMAT_VideoInfo2 && mt.cbFormat as usize >= size_of::<VIDEOINFOHEADER2>() {
                // SAFETY: format VIDEOINFOHEADER2 de taille suffisante.
                Some(unsafe { &(*(mt.pbFormat as *const VIDEOINFOHEADER2)).bmiHeader })
            } else {
                None
            }
        }
    }

    impl Drop for MediaType {
        fn drop(&mut self) {
            if self.0.is_null() {
                return;
            }
            // SAFETY: structure allouée par CoTaskMemAlloc côté DirectShow ;
            // on rend le format, la référence COM puis la structure.
            unsafe {
                let mt = &mut *self.0;
                if mt.cbFormat != 0 && !mt.pbFormat.is_null() {
                    CoTaskMemFree(Some(mt.pbFormat as *const _));
                }
                std::mem::ManuallyDrop::drop(&mut mt.pUnk);
                CoTaskMemFree(Some(self.0 as *const _));
            }
        }
    }

    /// Une capacité : type de média et bloc de capacités (absent pour les
    /// cartes Elgato qui n'ont pas `GetStreamCaps`).
    pub(crate) type Cap = (MediaType, Option<Vec<u8>>);

    /// `EnumPinCaps` (avec `EnumElgatoCaps`) : `None` si la broche n'a pas
    /// d'`IAMStreamConfig` ou refuse de compter ses capacités.
    pub(crate) fn pin_caps(pin: &IPin) -> Option<Vec<Cap>> {
        let config: IAMStreamConfig = pin.cast().ok()?;
        let (mut count, mut size) = (0i32, 0i32);
        // SAFETY: deux entiers de sortie valides.
        match unsafe { config.GetNumberOfCapabilities(&mut count, &mut size) } {
            Ok(()) => {
                let mut out = Vec::new();
                let mut buf = vec![0u8; size.max(0) as usize];
                for i in 0..count {
                    let mut mt = std::ptr::null_mut();
                    // SAFETY: tampon de la taille annoncée par la broche.
                    if unsafe { config.GetStreamCaps(i, &mut mt, buf.as_mut_ptr()) }.is_ok() && !mt.is_null() {
                        out.push((MediaType(mt), Some(buf.clone())));
                    }
                }
                Some(out)
            }
            Err(e) if e.code() == E_NOTIMPL => {
                let mut out = Vec::new();
                // SAFETY: énumération des types de la broche, un par un.
                if let Ok(types) = unsafe { pin.EnumMediaTypes() } {
                    loop {
                        let mut mt = [std::ptr::null_mut()];
                        // SAFETY: tableau d'un élément.
                        if unsafe { types.Next(&mut mt, None) }.0 != 0 || mt[0].is_null() {
                            break;
                        }
                        out.push((MediaType(mt[0]), None));
                    }
                }
                Some(out)
            }
            Err(_) => None,
        }
    }

    /// `PinConfigHasMajorType`
    fn config_has_major(pin: &IPin, kind: &GUID) -> bool {
        let Ok(config) = pin.cast::<IAMStreamConfig>() else { return false };
        let (mut count, mut size) = (0i32, 0i32);
        // SAFETY: deux entiers de sortie valides.
        if unsafe { config.GetNumberOfCapabilities(&mut count, &mut size) }.is_err() {
            return false;
        }
        let mut buf = vec![0u8; size.max(0) as usize];
        (0..count).any(|i| {
            let mut mt = std::ptr::null_mut();
            // SAFETY: tampon de la taille annoncée.
            unsafe { config.GetStreamCaps(i, &mut mt, buf.as_mut_ptr()) }.is_ok()
                && !mt.is_null()
                && MediaType(mt).get().majortype == *kind
        })
    }

    /// `PinHasMajorType`
    fn has_major(pin: &IPin, kind: &GUID) -> bool {
        if config_has_major(pin, kind) {
            return true;
        }
        // SAFETY: énumération des types de la broche.
        let Ok(types) = (unsafe { pin.EnumMediaTypes() }) else { return false };
        let mut mt = [std::ptr::null_mut()];
        // SAFETY: tableau d'un élément.
        if unsafe { types.Next(&mut mt, None) }.0 != 0 || mt[0].is_null() {
            return false;
        }
        MediaType(mt[0]).get().majortype == *kind
    }

    pub(crate) fn is_direction(pin: &IPin, dir: PIN_DIRECTION) -> bool {
        // SAFETY: simple requête sur la broche.
        unsafe { pin.QueryDirection() }.is_ok_and(|d| d == dir)
    }

    /// `PinIsCategory` : une broche sans `IKsPropertySet` est acceptée.
    fn is_category(pin: &IPin, category: &GUID) -> bool {
        let Ok(set) = pin.cast::<IKsPropertySet>() else { return true };
        let mut got = GUID::zeroed();
        let mut size = 0u32;
        // SAFETY: GUID de sortie de la taille annoncée.
        let r = unsafe {
            set.Get(
                &AMPROPSETID_Pin,
                AMPROPERTY_PIN_CATEGORY,
                std::ptr::null(),
                0,
                (&mut got as *mut GUID).cast(),
                size_of::<GUID>() as u32,
                &mut size,
            )
        };
        match r {
            Ok(()) => got == *category,
            Err(e) => e.code() == windows::Win32::Foundation::E_NOINTERFACE,
        }
    }

    pub(crate) fn pins(filter: &IBaseFilter) -> Vec<IPin> {
        let mut out = Vec::new();
        // SAFETY: énumération des broches du filtre.
        let Ok(e) = (unsafe { filter.EnumPins() }) else { return out };
        loop {
            let mut p = [None];
            // SAFETY: tableau d'un élément.
            if unsafe { e.Next(&mut p, None) }.0 != 0 {
                break;
            }
            match p[0].take() {
                Some(pin) => out.push(pin),
                None => break,
            }
        }
        out
    }

    /// `GetFilterPin` (sortie, catégorie capture).
    pub(crate) fn capture_pin(filter: &IBaseFilter, kind: &GUID) -> Option<IPin> {
        pins(filter)
            .into_iter()
            .find(|p| has_major(p, kind) && is_direction(p, PINDIR_OUTPUT) && is_category(p, &PIN_CATEGORY_CAPTURE))
    }

    /// `GetPinByName` (sortie).
    fn has_pin_named(filter: &IBaseFilter, name: &str) -> bool {
        pins(filter).iter().any(|p| {
            if !is_direction(p, PINDIR_OUTPUT) {
                return false;
            }
            let mut info = PIN_INFO::default();
            // SAFETY: structure de sortie ; le filtre retenu est relâché.
            if unsafe { p.QueryPinInfo(&mut info) }.is_err() {
                return false;
            }
            // SAFETY: référence ajoutée par QueryPinInfo.
            unsafe { std::mem::ManuallyDrop::drop(&mut info.pFilter) };
            let len = info.achName.iter().position(|&c| c == 0).unwrap_or(info.achName.len());
            String::from_utf16_lossy(&info.achName[..len]) == name
        })
    }

    /// `Get_FORMAT_VideoInfo_Data`
    pub(crate) fn video_cap((mt, data): &Cap) -> Option<VideoCap> {
        let m = mt.get();
        if m.formattype != FORMAT_VideoInfo || m.majortype != MEDIATYPE_Video {
            return None;
        }
        let bmih = mt.bitmap()?;
        let format = subtype_format(m.subtype.to_u128(), Some(bmih.biCompression))?;
        let mut c = VideoCap { format, ..VideoCap::default() };
        match data.as_deref().filter(|d| d.len() >= size_of::<VIDEO_STREAM_CONFIG_CAPS>()) {
            Some(d) => {
                // SAFETY: bloc d'au moins la taille de la structure.
                let v = unsafe { std::ptr::read_unaligned(d.as_ptr() as *const VIDEO_STREAM_CONFIG_CAPS) };
                c.min_interval = v.MinFrameInterval;
                c.max_interval = v.MaxFrameInterval;
                c.min_cx = v.MinOutputSize.cx;
                c.min_cy = v.MinOutputSize.cy;
                c.max_cx = v.MaxOutputSize.cx;
                c.max_cy = v.MaxOutputSize.cy;
                if c.min_cx == 0 || c.min_cy == 0 || c.max_cx == 0 || c.max_cy == 0 {
                    c.min_cx = bmih.biWidth;
                    c.max_cx = bmih.biWidth;
                    c.min_cy = bmih.biHeight;
                    c.max_cy = bmih.biHeight;
                }
                c.granularity_cx = v.OutputGranularityX.max(1);
                c.granularity_cy = v.OutputGranularityY.max(1);
            }
            None => {
                c.min_interval = 10_010_000_000 / 60_000;
                c.max_interval = c.min_interval;
                c.min_cx = bmih.biWidth;
                c.max_cx = bmih.biWidth;
                c.min_cy = bmih.biHeight;
                c.max_cy = bmih.biHeight;
                c.granularity_cx = 1;
                c.granularity_cy = 1;
            }
        }
        Some(c)
    }

    /// `KSCATEGORY_CAPTURE`
    const KSCATEGORY_CAPTURE: GUID = GUID::from_u128(0x65e8773d_8f56_11d0_a3b9_00a0c9223196);

    fn read_i4(bag: &IPropertyBag, key: PCWSTR) -> Option<i32> {
        let mut v = VARIANT::default();
        // SAFETY: VARIANT de sortie, vidé après lecture.
        unsafe {
            bag.Read(key, &mut v, None).ok()?;
            let out = (v.Anonymous.Anonymous.vt == VT_I4).then(|| i32::from(v.Anonymous.Anonymous.Anonymous.iVal));
            let _ = VariantClear(&mut v);
            out
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// `GetParentDeviceInstancePath`
    fn parent_instance_path(inst: &str) -> Option<String> {
        use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
            CM_Get_Device_IDW, CM_Get_Parent, CR_SUCCESS, SP_DEVINFO_DATA, SetupDiCreateDeviceInfoList,
            SetupDiDeleteDeviceInfo, SetupDiDestroyDeviceInfoList, SetupDiOpenDeviceInfoW,
        };
        let id = wide(inst);
        // SAFETY: liste d'informations créée puis détruite ici ; tampons locaux.
        unsafe {
            let list = SetupDiCreateDeviceInfoList(std::ptr::null(), std::ptr::null_mut());
            if list == 0 {
                return None;
            }
            let mut did: SP_DEVINFO_DATA = std::mem::zeroed();
            did.cbSize = size_of::<SP_DEVINFO_DATA>() as u32;
            let mut out = None;
            if SetupDiOpenDeviceInfoW(list, id.as_ptr(), std::ptr::null_mut(), 0, &mut did) != 0 {
                let mut parent = 0u32;
                if CM_Get_Parent(&mut parent, did.DevInst, 0) == CR_SUCCESS {
                    let mut buf = [0u16; 512];
                    if CM_Get_Device_IDW(parent, buf.as_mut_ptr(), buf.len() as u32, 0) == CR_SUCCESS {
                        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                        out = Some(String::from_utf16_lossy(&buf[..n]));
                    }
                }
                SetupDiDeleteDeviceInfo(list, &did);
            }
            SetupDiDestroyDeviceInfoList(list);
            out
        }
    }

    /// `GetAudioCaptureParentDeviceInstancePath` : l'interface waveIn du
    /// filtre audio (`WaveInId`), puis son parent.
    fn wave_in_parent(bag: &IPropertyBag) -> Option<String> {
        use windows_sys::Win32::Media::Audio::{HWAVEIN, waveInMessage};
        /// `DRV_QUERYDEVICEINTERFACE` (`DRV_RESERVED + 12`).
        const DRV_QUERYDEVICEINTERFACE: u32 = 0x0800 + 12;
        let id = read_i4(bag, w!("WaveInId"))?;
        let mut path = [0u16; 512];
        // SAFETY: l'identifiant du périphérique passe pour la poignée,
        // comme dans l'original ; tampon local et sa taille en octets.
        let res = unsafe {
            waveInMessage(
                id as usize as HWAVEIN,
                DRV_QUERYDEVICEINTERFACE,
                path.as_mut_ptr() as usize,
                size_of_val(&path),
            )
        };
        if res != 0 {
            return None;
        }
        let n = path.iter().position(|&c| c == 0).unwrap_or(path.len());
        let inst = super::device_instance_path(&String::from_utf16_lossy(&path[..n]))?;
        parent_instance_path(&inst)
    }

    /// `GetFriendlyName` : nom du périphérique vidéo de ce chemin.
    fn video_friendly_name(path: &str) -> Option<String> {
        monikers(&CLSID_VideoInputDeviceCategory)
            .into_iter()
            .find_map(|(_, bag)| (read_bstr(&bag, w!("DevicePath")).as_deref() == Some(path)).then_some(bag))
            .and_then(|bag| read_bstr(&bag, w!("FriendlyName")))
    }

    /// Monikers d'une catégorie et leur sac de propriétés.
    fn monikers(category: &GUID) -> Vec<(IMoniker, IPropertyBag)> {
        let mut out = Vec::new();
        // SAFETY: énumérateur système de DirectShow.
        let Ok(e): windows::core::Result<ICreateDevEnum> =
            (unsafe { CoCreateInstance(&CLSID_SystemDeviceEnum, None, CLSCTX_INPROC_SERVER) })
        else {
            return out;
        };
        let mut list: Option<IEnumMoniker> = None;
        // SAFETY: énumérateur de sortie (S_FALSE : aucun périphérique).
        if unsafe { e.CreateClassEnumerator(category, &mut list, 0) }.is_err() {
            return out;
        }
        let Some(list) = list else { return out };
        loop {
            let mut m: [Option<IMoniker>; 1] = [None];
            // SAFETY: tableau d'un élément.
            if unsafe { list.Next(&mut m, None) }.0 != 0 {
                break;
            }
            let Some(m) = m[0].take() else { break };
            // SAFETY: sac de propriétés du moniker.
            if let Ok(bag) = unsafe { m.BindToStorage::<_, _, IPropertyBag>(None, None) } {
                out.push((m, bag));
            }
        }
        out
    }

    /// `GetDeviceAudioFilterInternal`
    fn device_audio_filter_in(category: &GUID, vid_path: &str, match_name: bool) -> Option<IBaseFilter> {
        let vid_inst = super::device_instance_path(vid_path)?;
        if !super::is_uncoupled_device(&vid_inst) {
            return None;
        }
        let vid_name = if match_name { Some(video_friendly_name(vid_path)?) } else { None };
        let mut vid_parent: Option<Option<String>> = None;
        for (m, bag) in monikers(category) {
            let same = match read_bstr(&bag, w!("DevicePath")) {
                Some(p) if p == vid_path => continue,
                Some(p) => super::device_instance_path(&p).is_some_and(|a| a == vid_inst),
                None => {
                    let parent = vid_parent.get_or_insert_with(|| parent_instance_path(&vid_inst));
                    parent.is_some() && wave_in_parent(&bag).is_some_and(|a| Some(a) == *parent)
                }
            };
            if !same {
                continue;
            }
            let name_ok = match &vid_name {
                None => true,
                Some(v) => read_bstr(&bag, w!("FriendlyName")).is_some_and(|a| super::match_friendly_names(v, &a)),
            };
            if name_ok {
                // SAFETY: liaison du moniker à son filtre.
                if let Ok(f) = unsafe { m.BindToObject::<_, _, IBaseFilter>(None, None) } {
                    return Some(f);
                }
            }
        }
        None
    }

    /// `GetDeviceAudioFilter` : sources audio puis périphériques WDM, le
    /// nom apparié d'abord.
    pub(crate) fn device_audio_filter(vid_path: &str) -> Option<IBaseFilter> {
        device_audio_filter_in(&CLSID_AudioInputDeviceCategory, vid_path, true)
            .or_else(|| device_audio_filter_in(&KSCATEGORY_CAPTURE, vid_path, true))
            .or_else(|| device_audio_filter_in(&CLSID_AudioInputDeviceCategory, vid_path, false))
            .or_else(|| device_audio_filter_in(&KSCATEGORY_CAPTURE, vid_path, false))
    }

    fn read_bstr(bag: &IPropertyBag, key: PCWSTR) -> Option<String> {
        let mut v = VARIANT::default();
        // SAFETY: VARIANT de sortie, vidé après lecture.
        unsafe {
            bag.Read(key, &mut v, None).ok()?;
            let out =
                (v.Anonymous.Anonymous.vt == VT_BSTR).then(|| v.Anonymous.Anonymous.Anonymous.bstrVal.to_string());
            let _ = VariantClear(&mut v);
            out
        }
    }

    /// `EnumDevices` : (filtre, nom, chemin) de chaque périphérique de la
    /// catégorie, dans l'ordre du système.
    pub(crate) fn devices(category: &GUID) -> Vec<(IBaseFilter, String, String)> {
        let mut out = Vec::new();
        // SAFETY: création de l'énumérateur système de DirectShow.
        let Ok(e): windows::core::Result<ICreateDevEnum> =
            (unsafe { CoCreateInstance(&CLSID_SystemDeviceEnum, None, CLSCTX_INPROC_SERVER) })
        else {
            return out;
        };
        let mut monikers: Option<IEnumMoniker> = None;
        // SAFETY: énumérateur de sortie ; S_FALSE (aucun périphérique) le laisse vide.
        if unsafe { e.CreateClassEnumerator(category, &mut monikers, 0) }.is_err() {
            return out;
        }
        let Some(monikers) = monikers else { return out };
        let audio = *category == CLSID_AudioInputDeviceCategory;
        let mut decklink: Option<bool> = None;
        loop {
            let mut m: [Option<IMoniker>; 1] = [None];
            // SAFETY: tableau d'un élément.
            if unsafe { monikers.Next(&mut m, None) }.0 != 0 {
                break;
            }
            let Some(m) = m[0].take() else { break };
            // SAFETY: propriétés du moniker (nom, chemin).
            let Ok(bag) = (unsafe { m.BindToStorage::<_, _, IPropertyBag>(None, None) }) else { continue };
            let Some(name) = read_bstr(&bag, w!("FriendlyName")) else { continue };
            // Contournement d'OBS : les pilotes Decklink plantent si l'on
            // lie leur audio sans carte vidéo branchée.
            if audio && name.contains("Decklink") {
                let present = *decklink.get_or_insert_with(|| {
                    devices(&CLSID_VideoInputDeviceCategory).iter().any(|(_, n, _)| n.contains("Decklink"))
                });
                if !present {
                    continue;
                }
            }
            let path = read_bstr(&bag, w!("DevicePath")).unwrap_or_default();
            // SAFETY: liaison du moniker à son filtre.
            if let Ok(filter) = unsafe { m.BindToObject::<_, _, IBaseFilter>(None, None) } {
                out.push((filter, name, path));
            }
        }
        out
    }

    pub fn video_devices() -> Vec<VideoDevice> {
        let mut list = devices(&CLSID_VideoInputDeviceCategory);
        // `EnumExceptionVideoDevices`
        // SAFETY: création du filtre Elgato s'il est installé.
        if let Ok(f) = unsafe { CoCreateInstance::<_, IBaseFilter>(&CLSID_ELGATO, None, CLSCTX_INPROC_SERVER) } {
            list.push((f, "Elgato Game Capture HD".to_owned(), "__elgato".to_owned()));
        }
        let mut out = Vec::new();
        for (filter, name, path) in list {
            if encoded_by_name(&name) {
                out.push(encoded(&name, &path));
                continue;
            }
            let Some(pin) = capture_pin(&filter, &MEDIATYPE_Video) else {
                // `EnumExceptionVideoDevice` : HD PVR 2 (« 656 ») et Roxio (« TS Out »).
                if has_pin_named(&filter, "656") || has_pin_named(&filter, "TS Out") {
                    out.push(encoded(&name, &path));
                }
                continue;
            };
            let Some(caps) = pin_caps(&pin) else { continue };
            // Son : broche audio de capture, sinon filtre audio du même appareil.
            let attached = capture_pin(&filter, &MEDIATYPE_Audio).is_some();
            let separate = !attached && device_audio_filter(&path).is_some();
            out.push(VideoDevice {
                name,
                path,
                caps: caps.iter().filter_map(video_cap).collect(),
                audio_attached: attached || separate,
                separate_audio_filter: separate,
            });
        }
        out
    }

    pub fn audio_devices() -> Vec<AudioDevice> {
        devices(&CLSID_AudioInputDeviceCategory)
            .into_iter()
            .filter(|(filter, _, _)| capture_pin(filter, &MEDIATYPE_Audio).is_some_and(|p| pin_caps(&p).is_some()))
            .map(|(_, name, path)| AudioDevice { name, path })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `DevicePathToDeviceInstancePath`, `IsUncoupledDevice` et
    /// `MatchFriendlyNames` sur des chemins et noms inventés.
    #[test]
    fn appariement_du_son_separe() {
        let p = r"\\?\usb#vid_0fd9&pid_0099&mi_00#7&abc&0&0000#{65e8773d-8f56-11d0-a3b9-00a0c9223196}\global";
        assert_eq!(device_instance_path(p).as_deref(), Some(r"USB\VID_0FD9&PID_0099&MI_00\7&ABC&0&0000"));
        assert_eq!(device_instance_path(r"\??\pci#ven_1cd7#x#{g}").as_deref(), Some(r"PCI\VEN_1CD7\X"));
        assert_eq!(device_instance_path("usb#vid_0fd9#x"), None);
        assert!(is_uncoupled_device(r"USB\VID_0FD9&PID_0099"));
        assert!(!is_uncoupled_device(r"USB\VID_046D&PID_0825"));
        assert!(is_uncoupled_device(r"PCI\VEN_1461&DEV_0001"));
        assert!(is_uncoupled_device(r"PCI\VEN_10EE&DEV_0001&SUBSYS_00011CFA&REV_00"));
        assert!(!is_uncoupled_device(r"PCI\VEN_10EE&DEV_0001&SUBSYS_00011234"));
        assert!(!is_uncoupled_device(r"USB\VID_0F"));
        assert!(match_friendly_names("Game Capture HD60 S (Video)", "Game Capture HD60 S (Audio)"));
        assert!(match_friendly_names("Cam Link 4K", "Cam Link 4K"));
        assert!(match_friendly_names("Capture HDMI", "Capture Audio"));
        assert!(!match_friendly_names("Carte A", "Carte B"));
    }

    #[test]
    fn formats_de_libdshowcapture() {
        assert_eq!(fourcc(b"YUY2"), 0x3259_5559);
        assert_eq!(fourcc_guid(b"YUY2"), 0x32595559_0000_0010_8000_00aa00389b71);
        assert_eq!(subtype_format(fourcc_guid(b"MJPG"), None), Some(format::MJPEG));
        assert_eq!(subtype_format(fourcc_guid(b"IYUV"), None), Some(format::I420));
        assert_eq!(subtype_format(0xe436eb7d_524f_11ce_9f53_0020af0ba770, None), Some(format::XRGB));
        // Sous-type inconnu : le FOURCC de l'en-tête décide.
        assert_eq!(subtype_format(1, Some(fourcc(b"HDYC"))), Some(format::HDYC));
        assert_eq!(subtype_format(1, Some(0)), None);
        assert_eq!(subtype_format(1, None), None);
        assert!(encoded_by_name("AVerMedia C875 USB"));
        assert_eq!(encoded("x", "y").caps[0].min_interval, 166_833);
    }

    #[test]
    fn enumeration_reelle() {
        // Aucun périphérique n'est exigé : on vérifie que l'énumération
        // aboutit et que chaque capacité est cohérente.
        for d in video_devices() {
            assert!(!d.name.is_empty());
            for c in &d.caps {
                assert!(c.granularity_cx >= 1 && c.granularity_cy >= 1);
                assert!(c.format != format::ANY);
            }
        }
        for a in audio_devices() {
            assert!(!a.name.is_empty());
        }
    }
}
