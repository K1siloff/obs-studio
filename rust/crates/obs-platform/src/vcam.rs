//! File d'images de la caméra virtuelle (`shared-memory-queue.c` de
//! win-dshow) : mémoire partagée « OBSVirtualCamVideo » que lit le filtre
//! DirectShow « OBS Virtual Camera » installé avec OBS. Un en-tête
//! (`queue_header`) puis trois images NV12, chacune précédée de 32 octets
//! dont l'horodatage ; l'écrivain tourne sur les trois, le lecteur prend
//! la dernière écrite.

/// `SHARED_QUEUE_STATE_*`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueState {
    Invalid,
    Starting,
    Ready,
    Stopping,
}

impl QueueState {
    fn of(v: u32) -> Self {
        match v {
            1 => Self::Starting,
            2 => Self::Ready,
            3 => Self::Stopping,
            _ => Self::Invalid,
        }
    }
}

/// `CLSID_OBS_VirtualVideo` des versions officielles d'OBS.
pub const CLSID: &str = "{A3FCE0F5-3493-419F-958A-ABA1250EC20B}";

/// `ALIGN_SIZE(size, 32)`.
const fn align32(n: usize) -> usize {
    (n + 31) & !31
}

/// `FRAME_HEADER_SIZE`.
const FRAME_HEADER: usize = 32;

/// `struct queue_header`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Header {
    write_idx: u32,
    read_idx: u32,
    state: u32,
    offsets: [u32; 3],
    kind: u32,
    cx: u32,
    cy: u32,
    interval: u64,
    reserved: [u32; 8],
}

/// Décalages des trois images et taille de la mémoire
/// (`video_queue_create`).
pub fn layout(cx: u32, cy: u32) -> ([u32; 3], usize) {
    let frame = cx as usize * cy as usize * 3 / 2;
    let mut size = align32(std::mem::size_of::<Header>());
    let mut offsets = [0u32; 3];
    for o in &mut offsets {
        *o = size as u32;
        size = align32(size + frame + FRAME_HEADER);
    }
    (offsets, size)
}

/// Taille de l'en-tête (`sizeof(struct queue_header)`).
pub const fn header_size() -> usize {
    std::mem::size_of::<Header>()
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Memory::{
        CreateFileMappingW, FILE_MAP_ALL_ACCESS, FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
        OpenFileMappingW, PAGE_READWRITE, UnmapViewOfFile,
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// `VIDEO_NAME`.
    const NAME: &str = "OBSVirtualCamVideo";

    /// Correspondance ouverte et sa vue.
    struct Mapping {
        handle: HANDLE,
        view: *mut u8,
    }

    // La vue est une mémoire partagée entre processus, lue et écrite
    // champ par champ en volatil comme le fait le C.
    unsafe impl Send for Mapping {}

    impl Mapping {
        fn header(&self) -> *mut Header {
            self.view.cast()
        }
        fn read_u32(&self, field: impl Fn(*mut Header) -> *mut u32) -> u32 {
            // SAFETY : champ de l'en-tête, dans la vue.
            unsafe { std::ptr::read_volatile(field(self.header())) }
        }
        fn write_u32(&self, field: impl Fn(*mut Header) -> *mut u32, v: u32) {
            // SAFETY : champ de l'en-tête, dans la vue en écriture.
            unsafe { std::ptr::write_volatile(field(self.header()), v) }
        }
    }

    impl Drop for Mapping {
        fn drop(&mut self) {
            // SAFETY : vue et poignée obtenues par `MapViewOfFile` et
            // `Create/OpenFileMappingW`, libérées une fois.
            unsafe {
                UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.view.cast::<c_void>() });
                CloseHandle(self.handle);
            }
        }
    }

    /// `video_queue_t` côté écrivain.
    pub struct VideoQueue {
        map: Mapping,
        cy: u32,
        frames: [usize; 3],
        frame_len: usize,
    }

    impl VideoQueue {
        /// `video_queue_create` : `None` si une autre application tient
        /// déjà la file (`fail if already in use`) ou en cas d'échec.
        pub fn create(cx: u32, cy: u32, interval: u64) -> Option<Self> {
            let name = wide(NAME);
            let (offsets, size) = layout(cx, cy);
            // SAFETY : nom terminé par zéro.
            let existing = unsafe { OpenFileMappingW(FILE_MAP_READ, 0, name.as_ptr()) };
            if !existing.is_null() {
                // SAFETY : poignée valide.
                unsafe { CloseHandle(existing) };
                return None;
            }
            // SAFETY : mémoire anonyme de `size` octets, nom terminé par zéro.
            let handle = unsafe {
                CreateFileMappingW(
                    INVALID_HANDLE_VALUE,
                    std::ptr::null(),
                    PAGE_READWRITE,
                    0,
                    size as u32,
                    name.as_ptr(),
                )
            };
            if handle.is_null() {
                return None;
            }
            // SAFETY : poignée valide ; vue entière.
            let view = unsafe { MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, 0) }.Value.cast::<u8>();
            if view.is_null() {
                // SAFETY : poignée valide.
                unsafe { CloseHandle(handle) };
                return None;
            }
            let header = Header { state: 1, offsets, kind: 0, cx, cy, interval, ..Header::default() };
            // SAFETY : la vue fait au moins la taille de l'en-tête.
            unsafe { std::ptr::write_volatile(view.cast::<Header>(), header) };
            Some(Self {
                map: Mapping { handle, view },
                cy,
                frames: offsets.map(|o| o as usize),
                frame_len: cx as usize * cy as usize * 3 / 2,
            })
        }

        /// `video_queue_write` : `y` puis `uv` (NV12, `linesize` octets par
        /// ligne de luminance), horodatage en nanosecondes.
        pub fn write(&mut self, linesize: u32, y: &[u8], uv: &[u8], timestamp: u64) {
            let m = &self.map;
            let inc = m.read_u32(|h| unsafe { &raw mut (*h).write_idx }).wrapping_add(1);
            m.write_u32(|h| unsafe { &raw mut (*h).write_idx }, inc);
            let off = self.frames[(inc % 3) as usize];
            let size = linesize as usize * self.cy as usize;
            let (ylen, uvlen) = (size.min(y.len()), (size / 2).min(uv.len()));
            assert!(ylen + uvlen <= self.frame_len, "image plus grande que la file");
            // SAFETY : l'image et son en-tête tiennent dans la vue
            // (`layout`), les tailles sont bornées ci-dessus.
            unsafe {
                std::ptr::write_volatile(m.view.add(off).cast::<u64>(), timestamp);
                let dst = m.view.add(off + FRAME_HEADER);
                std::ptr::copy_nonoverlapping(y.as_ptr(), dst, ylen);
                std::ptr::copy_nonoverlapping(uv.as_ptr(), dst.add(size), uvlen);
            }
            m.write_u32(|h| unsafe { &raw mut (*h).read_idx }, inc);
            m.write_u32(|h| unsafe { &raw mut (*h).state }, 2);
        }
    }

    impl Drop for VideoQueue {
        /// `video_queue_close` côté écrivain : état « arrêt ».
        fn drop(&mut self) {
            self.map.write_u32(|h| unsafe { &raw mut (*h).state }, 3);
        }
    }

    /// `video_queue_t` côté lecteur (le filtre DirectShow).
    pub struct VideoQueueReader {
        map: Mapping,
        last_inc: u32,
        dup_counter: u32,
    }

    impl VideoQueueReader {
        /// `video_queue_open`.
        pub fn open() -> Option<Self> {
            let name = wide(NAME);
            // SAFETY : nom terminé par zéro.
            let handle = unsafe { OpenFileMappingW(FILE_MAP_READ, 0, name.as_ptr()) };
            if handle.is_null() {
                return None;
            }
            // SAFETY : poignée valide ; vue entière en lecture.
            let view = unsafe { MapViewOfFile(handle, FILE_MAP_READ, 0, 0, 0) }.Value.cast::<u8>();
            if view.is_null() {
                // SAFETY : poignée valide.
                unsafe { CloseHandle(handle) };
                return None;
            }
            Some(Self { map: Mapping { handle, view }, last_inc: 0, dup_counter: 0 })
        }

        /// `video_queue_get_info` : largeur, hauteur, intervalle (100 ns).
        pub fn info(&self) -> (u32, u32, u64) {
            // SAFETY : en-tête dans la vue.
            let h = unsafe { std::ptr::read_volatile(self.map.header()) };
            (h.cx, h.cy, h.interval)
        }

        /// `video_queue_state`.
        pub fn state(&self) -> QueueState {
            QueueState::of(self.map.read_u32(|h| unsafe { &raw mut (*h).state }))
        }

        /// `video_queue_read` sans mise à l'échelle : horodatage et image
        /// NV12 ; `None` à l'arrêt ou après dix lectures de la même image.
        pub fn read(&mut self) -> Option<(u64, Vec<u8>)> {
            // SAFETY : en-tête dans la vue.
            let h = unsafe { std::ptr::read_volatile(self.map.header()) };
            if h.state == 3 {
                return None;
            }
            let inc = h.read_idx;
            if inc == self.last_inc {
                self.dup_counter += 1;
                if self.dup_counter == 10 {
                    return None;
                }
            } else {
                self.dup_counter = 0;
                self.last_inc = inc;
            }
            let off = h.offsets[(inc % 3) as usize] as usize;
            let len = h.cx as usize * h.cy as usize * 3 / 2;
            // SAFETY : décalages et tailles écrits par l'écrivain
            // (`layout`), dans la vue.
            unsafe {
                let ts = std::ptr::read_volatile(self.map.view.add(off).cast::<u64>());
                let src = self.map.view.add(off + FRAME_HEADER);
                Some((ts, std::slice::from_raw_parts(src, len).to_vec()))
            }
        }
    }

    /// `vcam_installed(false)` : le filtre est inscrit (vue 32 bits du
    /// registre, comme OBS).
    pub fn installed() -> bool {
        use windows_sys::Win32::System::Registry::{
            HKEY, HKEY_CLASSES_ROOT, KEY_READ, KEY_WOW64_32KEY, RegCloseKey, RegOpenKeyExW,
        };
        let path = wide(&format!("CLSID\\{CLSID}"));
        let mut key: HKEY = std::ptr::null_mut();
        // SAFETY : chemin terminé par zéro, clé fermée si ouverte.
        unsafe {
            if RegOpenKeyExW(HKEY_CLASSES_ROOT, path.as_ptr(), 0, KEY_READ | KEY_WOW64_32KEY, &mut key) != 0 {
                return false;
            }
            RegCloseKey(key);
        }
        true
    }
}

#[cfg(windows)]
pub use win::{VideoQueue, VideoQueueReader, installed};

#[cfg(not(windows))]
pub fn installed() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// La file est unique sur la machine : un test à la fois.
    #[cfg(windows)]
    static FILE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn disposition_du_c() {
        // `struct queue_header` : 9 × 4 octets, bourrage, u64, 8 × 4.
        assert_eq!(header_size(), 80);
        let (offsets, size) = layout(1920, 1080);
        let frame = 1920 * 1080 * 3 / 2 + 32;
        assert_eq!(offsets[0], 96);
        assert_eq!(offsets[1] as usize, align32(96 + frame));
        assert_eq!(offsets[2] as usize, align32(offsets[1] as usize + frame));
        assert_eq!(size, align32(offsets[2] as usize + frame));
    }

    #[cfg(windows)]
    #[test]
    fn ecriture_puis_lecture() {
        let _seul = FILE.lock().unwrap_or_else(|e| e.into_inner());
        // Une autre application (OBS) peut tenir la file : rien à tester.
        let Some(mut q) = VideoQueue::create(4, 2, 333_333) else { return };
        let mut r = VideoQueueReader::open().expect("file ouverte");
        assert_eq!(r.info(), (4, 2, 333_333));
        assert_eq!(r.state(), QueueState::Starting);
        for i in 0..4u8 {
            let y = [i; 8];
            let uv = [i + 100; 4];
            q.write(4, &y, &uv, 1000 + u64::from(i));
            let (ts, img) = r.read().expect("image");
            assert_eq!(ts, 1000 + u64::from(i));
            assert_eq!(img, [[i; 8].as_slice(), [i + 100; 4].as_slice()].concat());
        }
        assert_eq!(r.state(), QueueState::Ready);
        // Deuxième écrivain refusé tant que la file est tenue.
        assert!(VideoQueue::create(4, 2, 1).is_none());
        // Même image relue : `None` à la dixième.
        let n = (0..10).filter(|_| r.read().is_some()).count();
        assert_eq!(n, 9);
        drop(q);
        assert_eq!(r.state(), QueueState::Stopping);
        assert!(r.read().is_none());
    }

    /// De bout en bout : la file écrite ici, lue par le vrai filtre
    /// DirectShow « OBS Virtual Camera » au travers de FFmpeg (`dshow`).
    /// Sauté sans filtre inscrit, sans ffmpeg.exe ou si OBS tient la file.
    #[cfg(windows)]
    #[test]
    fn lue_par_le_filtre_directshow() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let _seul = FILE.lock().unwrap_or_else(|e| e.into_inner());
        if !installed() {
            return;
        }
        let Ok(ffmpeg) = which("ffmpeg.exe") else { return };
        let (w, h) = (320u32, 240u32);
        let Some(mut q) = VideoQueue::create(w, h, 333_333) else { return };
        // Motif connu : luminance en dégradé, chroma par bandes.
        let y: Vec<u8> = (0..w * h).map(|i| (16 + (i % w) * 200 / w + (i / w) % 3) as u8).collect();
        let uv: Vec<u8> = (0..w * h / 2).map(|i| if i % 2 == 0 { 60 + (i / w) as u8 % 50 } else { 200 }).collect();
        q.write(w, &y, &uv, 0);
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let writer = {
            let (stop, y, uv) = (stop.clone(), y.clone(), uv.clone());
            std::thread::spawn(move || {
                let mut ts = 0;
                while !stop.load(Ordering::Acquire) {
                    ts += 33_333_333;
                    q.write(w, &y, &uv, ts);
                    std::thread::sleep(std::time::Duration::from_millis(33));
                }
            })
        };
        let out = std::process::Command::new(ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-f", "dshow", "-video_size", "320x240"])
            .args(["-pixel_format", "nv12", "-i", "video=OBS Virtual Camera", "-frames:v", "3"])
            .args(["-f", "rawvideo", "-pix_fmt", "nv12", "-"])
            .output()
            .expect("ffmpeg");
        stop.store(true, Ordering::Release);
        writer.join().expect("écrivain");
        assert!(out.status.success(), "ffmpeg : {}", String::from_utf8_lossy(&out.stderr));
        eprintln!("filtre DirectShow : {} octets relus", out.stdout.len());
        let frame = (w * h * 3 / 2) as usize;
        assert_eq!(out.stdout.len(), frame * 3);
        let want = [y.as_slice(), uv.as_slice()].concat();
        // La dernière image reçue est exactement celle écrite.
        assert!(out.stdout[frame * 2..] == want[..], "image différente de celle écrite");
    }

    /// Notre graphe DirectShow (`dshowcap`) lit la caméra virtuelle
    /// d'OBS dans les trois formats qu'elle propose : NV12 recopié, I420
    /// désentrelacé et YUY2 dont la chroma sert deux lignes
    /// (`tiny-nv12-scale.c`). Les octets reçus sont ceux attendus.
    #[cfg(windows)]
    #[test]
    fn lue_par_notre_graphe_directshow() {
        use crate::dshow::format;
        use crate::dshowcap::{Capture, Outcome, VideoConfig};
        use std::sync::atomic::{AtomicBool, Ordering};
        let _seul = FILE.lock().unwrap_or_else(|e| e.into_inner());
        if !installed() {
            return;
        }
        let (w, h) = (320u32, 240u32);
        let Some(mut q) = VideoQueue::create(w, h, 333_333) else { return };
        let y: Vec<u8> = (0..w * h).map(|i| (16 + (i % w) * 200 / w + (i / w) % 7) as u8).collect();
        let uv: Vec<u8> = (0..w * h / 2)
            .map(|i| if i % 2 == 0 { 40 + (i / w) as u8 % 90 } else { 230 - (i % w) as u8 / 4 })
            .collect();
        q.write(w, &y, &uv, 0);
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let writer = {
            let (stop, y, uv) = (stop.clone(), y.clone(), uv.clone());
            std::thread::spawn(move || {
                let mut ts = 0;
                while !stop.load(Ordering::Acquire) {
                    ts += 33_333_333;
                    q.write(w, &y, &uv, ts);
                    std::thread::sleep(std::time::Duration::from_millis(33));
                }
            })
        };
        let (wu, hu) = (w as usize, h as usize);
        let i420 =
            [y.clone(), uv.iter().step_by(2).copied().collect(), uv.iter().skip(1).step_by(2).copied().collect()]
                .concat();
        let mut yuy2 = Vec::with_capacity(wu * hu * 2);
        for r in 0..hu {
            let c = &uv[(r / 2) * wu..][..wu];
            for x in (0..wu).step_by(2) {
                yuy2.extend_from_slice(&[y[r * wu + x], c[x], y[r * wu + x + 1], c[x + 1]]);
            }
        }
        let nv12 = [y.clone(), uv.clone()].concat();
        for (fmt, want) in [(format::NV12, nv12), (format::I420, i420), (format::YUY2, yuy2)] {
            let (tx, rx) = std::sync::mpsc::channel();
            let cap = Capture::new(
                Box::new(move |s| {
                    if let Some(s) = s {
                        let _ = tx.send((s.data.to_vec(), s.cx, s.cy_abs, s.format, s.activated_format));
                    }
                }),
                Box::new(|_| {}),
            );
            assert!(cap.audio_active(), "son actif à la création, comme libobs");
            cap.activate(Box::new(move |devs| {
                let d = devs.iter().find(|d| d.name == "OBS Virtual Camera")?;
                // La caméra virtuelle n'a pas de son.
                assert!(!d.audio_attached && !d.separate_audio_filter);
                let audio = if d.audio_attached {
                    crate::dshowcap::AudioRequest::Setup {
                        custom: None,
                        separate: d.separate_audio_filter,
                        mode: crate::dshowcap::AudioMode::Capture,
                        sample_rate: 48000,
                    }
                } else {
                    crate::dshowcap::AudioRequest::NoAudio
                };
                let video = VideoConfig {
                    name: d.name.clone(),
                    path: d.path.clone(),
                    cx: 320,
                    cy_abs: 240,
                    frame_interval: 333_333,
                    internal_format: fmt,
                    format: fmt,
                    ..VideoConfig::default()
                };
                Some(crate::dshowcap::Activation { video, audio, buffering: crate::dshowcap::Buffering::Off })
            }));
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            let mut got = None;
            while std::time::Instant::now() < deadline {
                if let Ok(f) = rx.recv_timeout(std::time::Duration::from_millis(200)) {
                    if f.0 == want {
                        got = Some(f);
                        break;
                    }
                    got.get_or_insert(f);
                }
            }
            let outcome = cap.outcome();
            let Some((data, cx, cy, f, af)) = got else { panic!("aucune image en {fmt} ({outcome:?})") };
            assert!(data == want, "format {fmt} : {} octets, image différente", data.len());
            assert_eq!((cx, cy, f, af), (320, 240, fmt, fmt));
            match outcome {
                Some(Outcome::Started(c)) => assert_eq!((c.cx, c.cy_abs, c.format), (320, 240, fmt)),
                o => panic!("issue {o:?}"),
            }
            assert!(!cap.audio_active(), "pas de son : source muette pour le mixeur");
            assert!(cap.unbuffered());
            eprintln!("format {fmt} : {} octets reçus et identiques", data.len());
            cap.deactivate();
            while cap.done() < 2 {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert_eq!(cap.outcome(), Some(Outcome::Stopped));
        }
        stop.store(true, Ordering::Release);
        writer.join().expect("écrivain");
    }

    #[cfg(windows)]
    fn which(exe: &str) -> Result<std::path::PathBuf, ()> {
        let path = std::env::var_os("PATH").ok_or(())?;
        std::env::split_paths(&path).map(|d| d.join(exe)).find(|p| p.is_file()).ok_or(())
    }
}
