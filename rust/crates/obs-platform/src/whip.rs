//! Pair WebRTC d'envoi pour WHIP, par libdatachannel (`datachannel.dll`,
//! livrée avec OBS), comme `whip-output.cpp` d'OBS : piste audio Opus
//! (mid 0, type 111), piste vidéo H.264, HEVC ou AV1 (mid 1, type 96),
//! empaqueteur RTP, rapports d'émetteur (RTCP SR) et réponses aux NACK
//! chaînés, fragments de 1200 octets.
//!
//! La signalisation HTTP (offre postée, réponse, `Location`, DELETE) est
//! faite par l'appelant.

use std::path::Path;

/// Codec vidéo envoyé.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoCodec {
    H264,
    Hevc,
    Av1,
}

impl VideoCodec {
    /// Depuis le nom de codec d'avcodec (`h264`, `hevc`, `av1`).
    pub fn from_codec(name: &str) -> Option<Self> {
        match name {
            "h264" => Some(Self::H264),
            "hevc" | "h265" => Some(Self::Hevc),
            "av1" => Some(Self::Av1),
            _ => None,
        }
    }
}

/// État de la connexion (`rtcState`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    New,
    Connecting,
    Connected,
    Disconnected,
    Failed,
    Closed,
}

impl State {
    fn from_raw(v: i32) -> Self {
        match v {
            1 => Self::Connecting,
            2 => Self::Connected,
            3 => Self::Disconnected,
            4 => Self::Failed,
            5 => Self::Closed,
            _ => Self::New,
        }
    }
}

/// Pair d'envoi : offre locale, réponse du serveur, puis images et sons
/// encodés horodatés en microsecondes.
pub struct Peer {
    #[cfg(windows)]
    inner: imp::Peer,
}

impl Peer {
    /// Crée le pair et ses pistes ; rend l'offre SDP complète (candidats
    /// rassemblés), à poster au serveur WHIP.
    pub fn open(bin_dir: &Path, video: Option<VideoCodec>, audio: bool) -> Result<(Self, String), String> {
        #[cfg(windows)]
        {
            imp::Peer::open(bin_dir, video, audio).map(|(inner, sdp)| (Self { inner }, sdp))
        }
        #[cfg(not(windows))]
        {
            let _ = (bin_dir, video, audio);
            Err("WHIP disponible sous Windows seulement".into())
        }
    }

    /// Applique la réponse SDP du serveur.
    pub fn set_answer(&mut self, sdp: &str) -> Result<(), String> {
        #[cfg(windows)]
        {
            self.inner.set_answer(sdp)
        }
        #[cfg(not(windows))]
        {
            let _ = sdp;
            Err("WHIP disponible sous Windows seulement".into())
        }
    }

    pub fn state(&self) -> State {
        #[cfg(windows)]
        {
            self.inner.state()
        }
        #[cfg(not(windows))]
        {
            State::Closed
        }
    }

    /// Envoie une image (H.264/HEVC en Annex B, AV1 en unité temporelle) ;
    /// `dts` dans la base de temps `tb` (numérateur, dénominateur).
    pub fn send_video(&mut self, data: &[u8], dts: i64, tb: (i32, i32)) -> Result<(), String> {
        #[cfg(windows)]
        {
            self.inner.send(true, data, dts, tb)
        }
        #[cfg(not(windows))]
        {
            let _ = (data, dts, tb);
            Err("WHIP disponible sous Windows seulement".into())
        }
    }

    /// Envoie un paquet Opus.
    pub fn send_audio(&mut self, data: &[u8], dts: i64, tb: (i32, i32)) -> Result<(), String> {
        #[cfg(windows)]
        {
            self.inner.send(false, data, dts, tb)
        }
        #[cfg(not(windows))]
        {
            let _ = (data, dts, tb);
            Err("WHIP disponible sous Windows seulement".into())
        }
    }

    /// Octets confiés aux pistes.
    pub fn bytes(&self) -> u64 {
        #[cfg(windows)]
        {
            self.inner.bytes
        }
        #[cfg(not(windows))]
        {
            0
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::{State, VideoCodec};
    use crate::ffmpeg::imp::Lib;
    use std::ffi::{CStr, CString, c_char, c_int, c_void};
    use std::path::Path;
    use std::sync::atomic::{AtomicI32, Ordering};
    use std::sync::{Arc, OnceLock};
    use std::time::{Duration, Instant};

    /// `MAX_VIDEO_FRAGMENT_SIZE` d'OBS.
    const MAX_VIDEO_FRAGMENT_SIZE: u16 = 1200;
    /// `video_nack_buffer_size`.
    const VIDEO_NACK_BUFFER: u32 = 4000;
    const AUDIO_PT: c_int = 111;
    const VIDEO_PT: c_int = 96;
    const RTC_DIRECTION_SENDONLY: c_int = 1;
    const RTC_CODEC_H264: c_int = 0;
    const RTC_CODEC_H265: c_int = 3;
    const RTC_CODEC_AV1: c_int = 4;
    const RTC_CODEC_OPUS: c_int = 128;
    const RTC_NAL_SEPARATOR_START_SEQUENCE: c_int = 3;
    const RTC_OBU_PACKETIZED_TEMPORAL_UNIT: c_int = 1;
    const RTC_GATHERING_COMPLETE: c_int = 2;
    const RTC_LOG_WARNING: c_int = 3;

    // Dispositions de `rtc.h` (0.24 et suivantes) ; les champs ajoutés
    // depuis le sont en fin de structure, laissés à zéro.
    #[repr(C)]
    struct RtcConfiguration {
        ice_servers: *const *const c_char,
        ice_servers_count: c_int,
        proxy_server: *const c_char,
        bind_address: *const c_char,
        certificate_type: c_int,
        certificate_pem_file: *const c_char,
        key_pem_file: *const c_char,
        key_pem_pass: *const c_char,
        ice_transport_policy: c_int,
        enable_ice_tcp: bool,
        enable_ice_udp_mux: bool,
        disable_auto_negotiation: bool,
        force_media_transport: bool,
        port_range_begin: u16,
        port_range_end: u16,
        mtu: c_int,
        max_message_size: c_int,
        disable_fingerprint_verification: bool,
    }

    #[repr(C)]
    struct RtcTrackInit {
        direction: c_int,
        codec: c_int,
        payload_type: c_int,
        ssrc: u32,
        mid: *const c_char,
        name: *const c_char,
        msid: *const c_char,
        track_id: *const c_char,
        profile: *const c_char,
    }

    #[repr(C)]
    struct RtcPacketizerInit {
        ssrc: u32,
        cname: *const c_char,
        payload_type: u8,
        clock_rate: u32,
        sequence_number: u16,
        timestamp: u32,
        max_fragment_size: u16,
        nal_separator: c_int,
        obu_packetization: c_int,
        playout_delay_id: u8,
        playout_delay_min: u16,
        playout_delay_max: u16,
        color: [u8; 7],
    }

    impl Default for RtcPacketizerInit {
        fn default() -> Self {
            // SAFETY : entiers et pointeurs seulement ; zéro (nul) valable.
            unsafe { std::mem::zeroed() }
        }
    }

    type StateCb = unsafe extern "C" fn(c_int, c_int, *mut c_void);
    type LogCb = unsafe extern "C" fn(c_int, *const c_char);

    macro_rules! api {
        ($($name:ident : fn($($arg:ty),*) $(-> $ret:ty)?;)*) => {
            #[allow(non_snake_case)]
            struct Api {
                _lib: Lib,
                $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)*
            }

            impl Api {
                fn load(dir: &Path) -> Option<Self> {
                    let lib = Lib::open(&dir.join("datachannel.dll"))?;
                    // SAFETY : signatures de `rtc.h` pour ces symboles.
                    unsafe {
                        Some(Self {
                            $($name: std::mem::transmute::<*mut c_void, unsafe extern "C" fn($($arg),*) $(-> $ret)?>(
                                lib.sym(&CString::new(stringify!($name)).ok()?)?,
                            ),)*
                            _lib: lib,
                        })
                    }
                }
            }
        };
    }

    api! {
        rtcInitLogger: fn(c_int, Option<LogCb>);
        rtcCreatePeerConnection: fn(*const RtcConfiguration) -> c_int;
        rtcClosePeerConnection: fn(c_int) -> c_int;
        rtcDeletePeerConnection: fn(c_int) -> c_int;
        rtcSetUserPointer: fn(c_int, *mut c_void);
        rtcSetStateChangeCallback: fn(c_int, Option<StateCb>) -> c_int;
        rtcSetGatheringStateChangeCallback: fn(c_int, Option<StateCb>) -> c_int;
        rtcSetLocalDescription: fn(c_int, *const c_char) -> c_int;
        rtcGetLocalDescription: fn(c_int, *mut c_char, c_int) -> c_int;
        rtcSetRemoteDescription: fn(c_int, *const c_char, *const c_char) -> c_int;
        rtcAddTrackEx: fn(c_int, *const RtcTrackInit) -> c_int;
        rtcSetH264Packetizer: fn(c_int, *const RtcPacketizerInit) -> c_int;
        rtcSetH265Packetizer: fn(c_int, *const RtcPacketizerInit) -> c_int;
        rtcSetAV1Packetizer: fn(c_int, *const RtcPacketizerInit) -> c_int;
        rtcSetOpusPacketizer: fn(c_int, *const RtcPacketizerInit) -> c_int;
        rtcChainRtcpSrReporter: fn(c_int) -> c_int;
        rtcChainRtcpNackResponder: fn(c_int, u32) -> c_int;
        rtcSetTrackRtpTimestamp: fn(c_int, u32) -> c_int;
        rtcIsOpen: fn(c_int) -> bool;
        rtcSendMessage: fn(c_int, *const c_char, c_int) -> c_int;
    }

    // SAFETY : module chargé et adresses de fonctions, immuables ;
    // libdatachannel est sûre entre fils.
    unsafe impl Send for Api {}
    unsafe impl Sync for Api {}

    /// Bibliothèque chargée une fois pour toutes (ses fils lui survivent).
    fn api(dir: &Path) -> Result<&'static Api, String> {
        static API: OnceLock<Option<Api>> = OnceLock::new();
        let api = API
            .get_or_init(|| {
                let a = Api::load(dir)?;
                // SAFETY : rappel valable toute la vie du programme.
                unsafe { (a.rtcInitLogger)(RTC_LOG_WARNING, Some(on_log)) };
                Some(a)
            })
            .as_ref()
            .ok_or("libdatachannel introuvable (datachannel.dll d'OBS)")?;
        Ok(api)
    }

    unsafe extern "C" fn on_log(level: c_int, msg: *const c_char) {
        if msg.is_null() {
            return;
        }
        // SAFETY : message terminé par un zéro, valable pendant l'appel.
        let m = unsafe { CStr::from_ptr(msg) }.to_string_lossy();
        if level <= 2 {
            log::error!("[libdatachannel] {m}");
        } else {
            log::warn!("[libdatachannel] {m}");
        }
    }

    /// États partagés avec les rappels.
    #[derive(Default)]
    struct Shared {
        state: AtomicI32,
        gathering: AtomicI32,
    }

    unsafe extern "C" fn on_state(_pc: c_int, state: c_int, ptr: *mut c_void) {
        if !ptr.is_null() {
            // SAFETY : `ptr` est le `Shared` du pair, vivant tant que le
            // pair existe (libéré après `rtcDeletePeerConnection`).
            let s = unsafe { &*ptr.cast::<Shared>() };
            log::info!("PeerConnection state is now: {:?}", State::from_raw(state));
            s.state.store(state, Ordering::Release);
        }
    }

    unsafe extern "C" fn on_gathering(_pc: c_int, state: c_int, ptr: *mut c_void) {
        if !ptr.is_null() {
            // SAFETY : comme `on_state`.
            let s = unsafe { &*ptr.cast::<Shared>() };
            s.gathering.store(state, Ordering::Release);
        }
    }

    struct Track {
        id: c_int,
        clock: u32,
        base: u32,
    }

    pub(super) struct Peer {
        api: &'static Api,
        pc: c_int,
        shared: *const Shared,
        video: Option<Track>,
        audio: Option<Track>,
        pub(super) bytes: u64,
        // Chaînes lues par la bibliothèque à la création des pistes.
        _keep: Vec<CString>,
    }

    // SAFETY : identifiants entiers ; la bibliothèque est sûre entre fils.
    unsafe impl Send for Peer {}

    fn random() -> u32 {
        let mut b = [0u8; 4];
        let _ = getrandom::fill(&mut b);
        u32::from_le_bytes(b)
    }

    /// `signaling_media_id_valid_char`, 16 signes.
    fn media_id() -> String {
        const SET: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
        let mut b = [0u8; 16];
        let _ = getrandom::fill(&mut b);
        b.iter().map(|x| SET[*x as usize % SET.len()] as char).collect()
    }

    fn check(r: c_int, what: &str) -> Result<c_int, String> {
        if r < 0 { Err(format!("libdatachannel : {what} ({r})")) } else { Ok(r) }
    }

    impl Peer {
        pub(super) fn open(dir: &Path, video: Option<VideoCodec>, audio: bool) -> Result<(Self, String), String> {
            let api = api(dir)?;
            let cfg = RtcConfiguration {
                ice_servers: std::ptr::null(),
                ice_servers_count: 0,
                proxy_server: std::ptr::null(),
                bind_address: std::ptr::null(),
                certificate_type: 0,
                certificate_pem_file: std::ptr::null(),
                key_pem_file: std::ptr::null(),
                key_pem_pass: std::ptr::null(),
                ice_transport_policy: 0,
                enable_ice_tcp: false,
                enable_ice_udp_mux: false,
                disable_auto_negotiation: true,
                force_media_transport: false,
                port_range_begin: 0,
                port_range_end: 0,
                mtu: 0,
                max_message_size: 0,
                disable_fingerprint_verification: false,
            };
            // SAFETY : configuration complète, lue pendant l'appel.
            let pc = check(unsafe { (api.rtcCreatePeerConnection)(&cfg) }, "création du pair")?;
            let shared = Arc::into_raw(Arc::new(Shared::default()));
            let mut me = Self { api, pc, shared, video: None, audio: None, bytes: 0, _keep: Vec::new() };
            let mut keep = Vec::new();
            // SAFETY : `shared` vit jusqu'au `Drop` du pair.
            unsafe {
                (api.rtcSetUserPointer)(pc, shared.cast_mut().cast());
                (api.rtcSetStateChangeCallback)(pc, Some(on_state));
                (api.rtcSetGatheringStateChangeCallback)(pc, Some(on_gathering));
            }
            let msid = media_id();
            let cname = CString::new(media_id()).map_err(|e| e.to_string())?;
            let base_ssrc = random();
            let mut add = |codec: c_int, pt: c_int, ssrc: u32, mid: &str, kind: &str| -> Result<c_int, String> {
                let mid = CString::new(mid).map_err(|e| e.to_string())?;
                let ms = CString::new(msid.as_str()).map_err(|e| e.to_string())?;
                let tid = CString::new(format!("{msid}-{kind}")).map_err(|e| e.to_string())?;
                let init = RtcTrackInit {
                    direction: RTC_DIRECTION_SENDONLY,
                    codec,
                    payload_type: pt,
                    ssrc,
                    mid: mid.as_ptr(),
                    name: cname.as_ptr(),
                    msid: ms.as_ptr(),
                    track_id: tid.as_ptr(),
                    profile: std::ptr::null(),
                };
                // SAFETY : chaînes vivantes pendant l'appel.
                let tr = check(unsafe { (api.rtcAddTrackEx)(pc, &init) }, "ajout d'une piste")?;
                keep.extend([mid, ms, tid]);
                Ok(tr)
            };
            if audio {
                let tr = add(RTC_CODEC_OPUS, AUDIO_PT, base_ssrc, "0", "audio")?;
                let base = random();
                let init = RtcPacketizerInit {
                    ssrc: base_ssrc,
                    cname: cname.as_ptr(),
                    payload_type: AUDIO_PT as u8,
                    clock_rate: 48_000,
                    sequence_number: random() as u16,
                    timestamp: base,
                    ..Default::default()
                };
                // SAFETY : piste créée ci-dessus, structure complète.
                unsafe {
                    check((api.rtcSetOpusPacketizer)(tr, &init), "empaqueteur Opus")?;
                    check((api.rtcChainRtcpSrReporter)(tr), "rapports RTCP")?;
                    check((api.rtcChainRtcpNackResponder)(tr, 0), "réponses NACK")?;
                }
                me.audio = Some(Track { id: tr, clock: 48_000, base });
            }
            if let Some(codec) = video {
                let ssrc = base_ssrc.wrapping_add(1);
                let raw = match codec {
                    VideoCodec::H264 => RTC_CODEC_H264,
                    VideoCodec::Hevc => RTC_CODEC_H265,
                    VideoCodec::Av1 => RTC_CODEC_AV1,
                };
                let tr = add(raw, VIDEO_PT, ssrc, "1", "video")?;
                let base = random();
                let init = RtcPacketizerInit {
                    ssrc,
                    cname: cname.as_ptr(),
                    payload_type: VIDEO_PT as u8,
                    clock_rate: 90_000,
                    sequence_number: random() as u16,
                    timestamp: base,
                    max_fragment_size: MAX_VIDEO_FRAGMENT_SIZE,
                    nal_separator: RTC_NAL_SEPARATOR_START_SEQUENCE,
                    obu_packetization: RTC_OBU_PACKETIZED_TEMPORAL_UNIT,
                    ..Default::default()
                };
                // SAFETY : comme pour l'audio.
                unsafe {
                    let set = match codec {
                        VideoCodec::H264 => api.rtcSetH264Packetizer,
                        VideoCodec::Hevc => api.rtcSetH265Packetizer,
                        VideoCodec::Av1 => api.rtcSetAV1Packetizer,
                    };
                    check(set(tr, &init), "empaqueteur vidéo")?;
                    check((api.rtcChainRtcpSrReporter)(tr), "rapports RTCP")?;
                    check((api.rtcChainRtcpNackResponder)(tr, VIDEO_NACK_BUFFER), "réponses NACK")?;
                }
                me.video = Some(Track { id: tr, clock: 90_000, base });
            }
            keep.push(cname);
            me._keep = keep;
            // SAFETY : pair valide ; type d'offre terminé par un zéro.
            check(unsafe { (api.rtcSetLocalDescription)(pc, c"offer".as_ptr()) }, "offre locale")?;
            // Candidats rassemblés avant l'envoi de l'offre.
            let t0 = Instant::now();
            while me.shared().gathering.load(Ordering::Acquire) != RTC_GATHERING_COMPLETE {
                if t0.elapsed() > Duration::from_secs(5) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            let mut buf = vec![0u8; 64 * 1024];
            // SAFETY : tampon de la taille annoncée.
            let n = check(
                unsafe { (api.rtcGetLocalDescription)(pc, buf.as_mut_ptr().cast(), buf.len() as c_int) },
                "lecture de l'offre",
            )?;
            buf.truncate((n as usize).saturating_sub(1));
            let sdp = String::from_utf8_lossy(&buf).into_owned();
            Ok((me, sdp))
        }

        fn shared(&self) -> &Shared {
            // SAFETY : libéré seulement dans `Drop`.
            unsafe { &*self.shared }
        }

        pub(super) fn set_answer(&mut self, sdp: &str) -> Result<(), String> {
            let sdp = CString::new(sdp).map_err(|_| "réponse SDP invalide".to_owned())?;
            // SAFETY : pair valide, chaînes terminées.
            check(
                unsafe { (self.api.rtcSetRemoteDescription)(self.pc, sdp.as_ptr(), c"answer".as_ptr()) },
                "réponse SDP refusée",
            )?;
            Ok(())
        }

        pub(super) fn state(&self) -> State {
            State::from_raw(self.shared().state.load(Ordering::Acquire))
        }

        /// `WHIPOutput::Send` : l'horodatage RTP suit le DTS, même origine
        /// pour les deux pistes, converti sans passer par des microsecondes
        /// (33 333 µs ne font pas 3000 pas à 90 kHz).
        pub(super) fn send(&mut self, video: bool, data: &[u8], dts: i64, tb: (i32, i32)) -> Result<(), String> {
            let api = self.api;
            let Some(t) = (if video { self.video.as_mut() } else { self.audio.as_mut() }) else {
                return Ok(());
            };
            // SAFETY : piste du pair.
            if !unsafe { (api.rtcIsOpen)(t.id) } {
                return Ok(());
            }
            let (num, den) = (i128::from(tb.0), i128::from(tb.1.max(1)));
            let ticks = ((i128::from(dts) * num * i128::from(t.clock) * 2 + den) / (2 * den)) as i64;
            let ts = t.base.wrapping_add(ticks as u32);
            // SAFETY : piste du pair ; tampon lu pendant l'appel.
            unsafe {
                check((api.rtcSetTrackRtpTimestamp)(t.id, ts), "horodatage RTP")?;
                check((api.rtcSendMessage)(t.id, data.as_ptr().cast(), data.len() as c_int), "envoi")?;
            }
            self.bytes += data.len() as u64;
            Ok(())
        }
    }

    impl Drop for Peer {
        fn drop(&mut self) {
            // SAFETY : pair créé par `open`, supprimé une fois ; plus aucun
            // rappel après `rtcDeletePeerConnection`.
            unsafe {
                (self.api.rtcSetStateChangeCallback)(self.pc, None);
                (self.api.rtcSetGatheringStateChangeCallback)(self.pc, None);
                (self.api.rtcClosePeerConnection)(self.pc);
                (self.api.rtcDeletePeerConnection)(self.pc);
                drop(Arc::from_raw(self.shared));
            }
        }
    }
}
