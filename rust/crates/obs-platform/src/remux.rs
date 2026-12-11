//! Conversion d'un enregistrement vers un autre conteneur sans réencodage
//! (`media-remux.c` de libobs) : mêmes appels à FFmpeg, faits avec les DLL
//! livrées avec OBS (`avformat`, `avcodec`, `avutil` de `bin/64bit`).
//!
//! Les champs lus ou écrits dans les structures de FFmpeg le sont à leurs
//! positions publiques, identiques dans FFmpeg 7 et 8 (`avformat-61` / `62`).

use std::path::Path;

/// `media_remux_job_create`, `_process` puis `_destroy` : vrai si la
/// conversion a abouti. `progress` reçoit le pourcentage lu (position dans
/// le fichier source) et rend faux pour arrêter.
///
/// En plus d'OBS, les chapitres du fichier source sont gardés.
pub fn remux(bin_dir: &Path, input: &str, output: &str, progress: &mut dyn FnMut(f32) -> bool) -> bool {
    remux_with_chapters(bin_dir, input, output, &[], progress)
}

/// [`remux`] en écrivant ces chapitres : début en millisecondes, titre
/// (aucun : ceux du fichier source).
pub fn remux_with_chapters(
    bin_dir: &Path,
    input: &str,
    output: &str,
    chapters: &[(i64, String)],
    progress: &mut dyn FnMut(f32) -> bool,
) -> bool {
    #[cfg(windows)]
    {
        imp::remux(bin_dir, input, output, chapters, progress)
    }
    #[cfg(not(windows))]
    {
        let _ = (bin_dir, input, output, chapters, progress);
        false
    }
}

/// FFmpeg d'OBS utilisable pour convertir.
pub fn available(bin_dir: &Path) -> bool {
    #[cfg(windows)]
    {
        imp::Api::load(bin_dir).is_some()
    }
    #[cfg(not(windows))]
    {
        let _ = bin_dir;
        false
    }
}

#[cfg(windows)]
mod imp {
    use crate::ffmpeg::imp::Lib;
    use std::ffi::{CString, c_char, c_int, c_uint, c_void};
    use std::path::Path;

    type Ptr = *mut c_void;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Rational {
        num: c_int,
        den: c_int,
    }

    // Positions dans les structures (64 bits, FFmpeg 7 et 8).
    const FMT_OFORMAT: usize = 16;
    const FMT_PB: usize = 32;
    const FMT_NB_STREAMS: usize = 44;
    const FMT_STREAMS: usize = 48;
    const FMT_NB_CHAPTERS: usize = 72;
    const FMT_CHAPTERS: usize = 80;
    const FMT_DURATION: usize = 104;
    // `struct AVChapter`.
    const CHAPTER_SIZE: usize = 40;
    const CH_ID: usize = 0;
    const CH_TIME_BASE: usize = 8;
    const CH_START: usize = 16;
    const CH_END: usize = 24;
    const CH_METADATA: usize = 32;
    const OFMT_FLAGS: usize = 44;
    const OFMT_CODEC_TAG: usize = 48;
    const ST_CODECPAR: usize = 16;
    const ST_TIME_BASE: usize = 32;
    const ST_METADATA: usize = 80;
    const PAR_CODEC_TYPE: usize = 0;
    const PAR_CODEC_ID: usize = 4;
    const PAR_CODEC_TAG: usize = 8;
    const PAR_CH_LAYOUT: usize = 128;
    const PKT_PTS: usize = 8;
    const PKT_DTS: usize = 16;
    const PKT_STREAM_INDEX: usize = 36;
    const PKT_DURATION: usize = 64;
    const PKT_POS: usize = 72;

    const AVMEDIA_TYPE_AUDIO: c_int = 1;
    const AVMEDIA_TYPE_DATA: c_int = 2;
    const AV_CODEC_ID_HEVC: c_int = 173;
    const AVFMT_NOFILE: c_int = 1;
    const AVIO_FLAG_WRITE: c_int = 2;
    const AV_ROUND_NEAR_INF: c_int = 5;
    const AV_ROUND_PASS_MINMAX: c_int = 8192;
    const AV_CHANNEL_ORDER_NATIVE: c_int = 1;
    const AV_CH_LAYOUT_4POINT1: u64 = 0x10F;
    const fn mktag(a: u8, b: u8, c: u8, d: u8) -> u32 {
        a as u32 | (b as u32) << 8 | (c as u32) << 16 | (d as u32) << 24
    }
    const AVERROR_EOF: c_int = -(mktag(b'E', b'O', b'F', b' ') as c_int);
    const AVERROR_INVALIDDATA: c_int = -(mktag(b'I', b'N', b'D', b'A') as c_int);
    const EINVAL: c_int = 22;

    /// # Safety
    /// `p + off` désigne un champ de type `T` d'une structure vivante.
    unsafe fn get<T: Copy>(p: Ptr, off: usize) -> T {
        // SAFETY : garanti par l'appelant.
        unsafe { p.cast::<u8>().add(off).cast::<T>().read_unaligned() }
    }

    /// # Safety
    /// Comme `get`.
    unsafe fn set<T>(p: Ptr, off: usize, v: T) {
        // SAFETY : garanti par l'appelant.
        unsafe { p.cast::<u8>().add(off).cast::<T>().write_unaligned(v) }
    }

    fn field(p: Ptr, off: usize) -> Ptr {
        p.cast::<u8>().wrapping_add(off).cast()
    }

    macro_rules! api {
        ($($name:ident : $lib:ident => fn($($arg:ty),*) $(-> $ret:ty)?;)*) => {
            pub(crate) struct Api {
                _libs: [Lib; 3],
                $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)*
            }

            impl Api {
                pub(crate) fn load(dir: &Path) -> Option<Self> {
                    let (f, c, u) = [("62", "62", "60"), ("61", "61", "59")].into_iter().find(|(f, c, u)| {
                        [format!("avformat-{f}.dll"), format!("avcodec-{c}.dll"), format!("avutil-{u}.dll")]
                            .iter()
                            .all(|n| dir.join(n).is_file())
                    })?;
                    let avutil = Lib::open(&dir.join(format!("avutil-{u}.dll")))?;
                    let avcodec = Lib::open(&dir.join(format!("avcodec-{c}.dll")))?;
                    let avformat = Lib::open(&dir.join(format!("avformat-{f}.dll")))?;
                    let sym = |lib: &str, name: &str| {
                        let l = match lib {
                            "avformat" => &avformat,
                            "avcodec" => &avcodec,
                            _ => &avutil,
                        };
                        l.sym(&CString::new(name).ok()?)
                    };
                    // SAFETY : signatures publiques de FFmpeg pour ces symboles.
                    unsafe {
                        Some(Self {
                            $($name: std::mem::transmute::<*mut c_void, unsafe extern "C" fn($($arg),*) $(-> $ret)?>(
                                sym(stringify!($lib), stringify!($name))?,
                            ),)*
                            _libs: [avformat, avcodec, avutil],
                        })
                    }
                }
            }
        };
    }

    api! {
        avformat_open_input: avformat => fn(*mut Ptr, *const c_char, Ptr, Ptr) -> c_int;
        avformat_find_stream_info: avformat => fn(Ptr, Ptr) -> c_int;
        avformat_alloc_output_context2: avformat => fn(*mut Ptr, Ptr, *const c_char, *const c_char) -> c_int;
        avformat_new_stream: avformat => fn(Ptr, Ptr) -> Ptr;
        av_codec_get_id: avformat => fn(Ptr, c_uint) -> c_int;
        avio_open: avformat => fn(*mut Ptr, *const c_char, c_int) -> c_int;
        avformat_write_header: avformat => fn(Ptr, Ptr) -> c_int;
        av_read_frame: avformat => fn(Ptr, Ptr) -> c_int;
        av_interleaved_write_frame: avformat => fn(Ptr, Ptr) -> c_int;
        av_write_trailer: avformat => fn(Ptr) -> c_int;
        avformat_close_input: avformat => fn(*mut Ptr);
        avio_close: avformat => fn(Ptr) -> c_int;
        avformat_free_context: avformat => fn(Ptr);
        avcodec_parameters_copy: avcodec => fn(Ptr, Ptr) -> c_int;
        av_packet_alloc: avcodec => fn() -> Ptr;
        av_packet_unref: avcodec => fn(Ptr);
        av_packet_free: avcodec => fn(*mut Ptr);
        av_mallocz: avutil => fn(usize) -> Ptr;
        av_dict_set: avutil => fn(*mut Ptr, *const c_char, *const c_char, c_int) -> c_int;
        av_dict_copy: avutil => fn(*mut Ptr, Ptr, c_int) -> c_int;
        av_channel_layout_default: avutil => fn(Ptr, c_int);
        av_rescale_q_rnd: avutil => fn(i64, Rational, Rational, c_int) -> i64;
        av_rescale_q: avutil => fn(i64, Rational, Rational) -> i64;
    }

    /// `struct media_remux_job`.
    struct Job<'a> {
        api: &'a Api,
        in_size: i64,
        ifmt: Ptr,
        ofmt: Ptr,
        /// Flux de sortie de chaque flux d'entrée (`None` : pas repris).
        map: Vec<Option<usize>>,
    }

    impl Job<'_> {
        /// `streams[i]`.
        ///
        /// # Safety
        /// `ctx` est un contexte ouvert et `i < nb_streams`.
        unsafe fn stream(ctx: Ptr, i: usize) -> Ptr {
            // SAFETY : garanti par l'appelant.
            unsafe { *get::<*const Ptr>(ctx, FMT_STREAMS).add(i) }
        }

        fn no_file(&self) -> bool {
            // SAFETY : contexte de sortie créé, `oformat` toujours défini.
            unsafe { get::<c_int>(get::<Ptr>(self.ofmt, FMT_OFORMAT), OFMT_FLAGS) & AVFMT_NOFILE != 0 }
        }

        /// `init_input`.
        fn init_input(&mut self, input: &CString) -> bool {
            let a = self.api;
            // SAFETY : appels de FFmpeg sur un contexte qu'il alloue.
            unsafe {
                if (a.avformat_open_input)(&mut self.ifmt, input.as_ptr(), std::ptr::null_mut(), std::ptr::null_mut())
                    < 0
                {
                    return false;
                }
                (a.avformat_find_stream_info)(self.ifmt, std::ptr::null_mut()) >= 0
            }
        }

        /// `init_output`.
        fn init_output(&mut self, output: &CString) -> bool {
            let a = self.api;
            // SAFETY : contextes alloués par FFmpeg ; champs lus et écrits à
            // leurs positions publiques.
            unsafe {
                (a.avformat_alloc_output_context2)(
                    &mut self.ofmt,
                    std::ptr::null_mut(),
                    std::ptr::null(),
                    output.as_ptr(),
                );
                if self.ofmt.is_null() {
                    return false;
                }
                let n = get::<c_uint>(self.ifmt, FMT_NB_STREAMS) as usize;
                let oformat = get::<Ptr>(self.ofmt, FMT_OFORMAT);
                let tags = get::<Ptr>(oformat, OFMT_CODEC_TAG);
                let hvc1 = mktag(b'h', b'v', b'c', b'1');
                let chapters = get::<c_uint>(self.ifmt, FMT_NB_CHAPTERS) > 0;
                let mut out = 0;
                for i in 0..n {
                    let ist = Self::stream(self.ifmt, i);
                    // La piste de texte des chapitres d'un MP4 : réécrite à
                    // partir des chapitres lus.
                    let kind = get::<c_int>(get::<Ptr>(ist, ST_CODECPAR), PAR_CODEC_TYPE);
                    if chapters && kind == AVMEDIA_TYPE_DATA {
                        self.map.push(None);
                        continue;
                    }
                    self.map.push(Some(out));
                    out += 1;
                    let ost = (a.avformat_new_stream)(self.ofmt, std::ptr::null_mut());
                    if ost.is_null() {
                        return false;
                    }
                    let ipar = get::<Ptr>(ist, ST_CODECPAR);
                    let opar = get::<Ptr>(ost, ST_CODECPAR);
                    if (a.avcodec_parameters_copy)(opar, ipar) < 0 {
                        return false;
                    }
                    (a.av_dict_copy)(field(ost, ST_METADATA).cast(), get::<Ptr>(ist, ST_METADATA), 0);
                    // HEVC marqué « hvc1 » quand le format le permet, sinon
                    // étiquette choisie par FFmpeg.
                    let tag = if get::<c_int>(ipar, PAR_CODEC_ID) == AV_CODEC_ID_HEVC
                        && !tags.is_null()
                        && (a.av_codec_get_id)(tags, hvc1) == get::<c_int>(opar, PAR_CODEC_ID)
                    {
                        hvc1
                    } else {
                        0
                    };
                    set::<u32>(opar, PAR_CODEC_TAG, tag);
                    if get::<c_int>(ipar, PAR_CODEC_TYPE) == AVMEDIA_TYPE_AUDIO {
                        let channels = get::<c_int>(ipar, PAR_CH_LAYOUT + 4);
                        (a.av_channel_layout_default)(field(opar, PAR_CH_LAYOUT), channels);
                        // 5 canaux : 4.1 (OBS ne gère pas le 5.0 par défaut).
                        if channels == 5 {
                            set::<c_int>(opar, PAR_CH_LAYOUT, AV_CHANNEL_ORDER_NATIVE);
                            set::<c_int>(opar, PAR_CH_LAYOUT + 4, 5);
                            set::<u64>(opar, PAR_CH_LAYOUT + 8, AV_CH_LAYOUT_4POINT1);
                            set::<Ptr>(opar, PAR_CH_LAYOUT + 16, std::ptr::null_mut());
                        }
                    }
                }
                if !self.no_file()
                    && (a.avio_open)(field(self.ofmt, FMT_PB).cast(), output.as_ptr(), AVIO_FLAG_WRITE) < 0
                {
                    return false;
                }
            }
            true
        }

        /// Chapitres de la sortie : ceux donnés, sinon ceux de l'entrée.
        fn set_chapters(&mut self, chapters: &[(i64, String)]) {
            let a = self.api;
            // SAFETY : champs publics de contextes vivants ; mémoire allouée
            // par FFmpeg, rendue par `avformat_free_context`.
            unsafe {
                if chapters.is_empty() {
                    // Les chapitres passent d'un contexte à l'autre.
                    let n = get::<c_uint>(self.ifmt, FMT_NB_CHAPTERS);
                    let p = get::<Ptr>(self.ifmt, FMT_CHAPTERS);
                    set::<c_uint>(self.ifmt, FMT_NB_CHAPTERS, 0);
                    set::<Ptr>(self.ifmt, FMT_CHAPTERS, std::ptr::null_mut());
                    set::<c_uint>(self.ofmt, FMT_NB_CHAPTERS, n);
                    set::<Ptr>(self.ofmt, FMT_CHAPTERS, p);
                    return;
                }
                // Durée en microsecondes.
                let end = get::<i64>(self.ifmt, FMT_DURATION) / 1000;
                let list = (a.av_mallocz)(size_of::<Ptr>() * chapters.len()).cast::<Ptr>();
                if list.is_null() {
                    return;
                }
                let mut n = 0;
                for (i, (start, title)) in chapters.iter().enumerate() {
                    let (Ok(title), c) = (CString::new(title.replace('\0', "")), (a.av_mallocz)(CHAPTER_SIZE)) else {
                        break;
                    };
                    if c.is_null() {
                        break;
                    }
                    let next = chapters.get(i + 1).map_or(end, |(s, _)| *s);
                    set::<i64>(c, CH_ID, i as i64);
                    set::<Rational>(c, CH_TIME_BASE, Rational { num: 1, den: 1000 });
                    set::<i64>(c, CH_START, *start);
                    set::<i64>(c, CH_END, next.max(*start + 1));
                    (a.av_dict_set)(field(c, CH_METADATA).cast(), c"title".as_ptr(), title.as_ptr(), 0);
                    *list.add(n) = c;
                    n += 1;
                }
                set::<c_uint>(self.ofmt, FMT_NB_CHAPTERS, n as c_uint);
                set::<Ptr>(self.ofmt, FMT_CHAPTERS, list.cast());
            }
        }

        /// `process_packets`.
        fn process_packets(&mut self, progress: &mut dyn FnMut(f32) -> bool) -> c_int {
            let a = self.api;
            // SAFETY : paquet alloué par FFmpeg, flux d'entrée et de sortie
            // existants (`map`).
            unsafe {
                let mut pkt = (a.av_packet_alloc)();
                if pkt.is_null() {
                    return -12;
                }
                let mut ret;
                let mut throttle = 0;
                loop {
                    ret = (a.av_read_frame)(self.ifmt, pkt);
                    if ret < 0 {
                        break;
                    }
                    throttle += 1;
                    if throttle > 11 {
                        let pos = get::<i64>(pkt, PKT_POS);
                        if !progress(pos as f32 / self.in_size as f32 * 100.0) {
                            (a.av_packet_unref)(pkt);
                            break;
                        }
                        throttle = 0;
                    }
                    let idx = get::<c_int>(pkt, PKT_STREAM_INDEX) as usize;
                    let Some(to) = self.map.get(idx).copied().flatten() else {
                        (a.av_packet_unref)(pkt);
                        continue;
                    };
                    let itb = get::<Rational>(Self::stream(self.ifmt, idx), ST_TIME_BASE);
                    let otb = get::<Rational>(Self::stream(self.ofmt, to), ST_TIME_BASE);
                    set::<c_int>(pkt, PKT_STREAM_INDEX, to as c_int);
                    let rnd = AV_ROUND_NEAR_INF | AV_ROUND_PASS_MINMAX;
                    set::<i64>(pkt, PKT_PTS, (a.av_rescale_q_rnd)(get::<i64>(pkt, PKT_PTS), itb, otb, rnd));
                    set::<i64>(pkt, PKT_DTS, (a.av_rescale_q_rnd)(get::<i64>(pkt, PKT_DTS), itb, otb, rnd));
                    let d = (a.av_rescale_q)(get::<i64>(pkt, PKT_DURATION), itb, otb) as c_int;
                    set::<i64>(pkt, PKT_DURATION, i64::from(d));
                    set::<i64>(pkt, PKT_POS, -1);
                    ret = (a.av_interleaved_write_frame)(self.ofmt, pkt);
                    (a.av_packet_unref)(pkt);
                    if ret < 0 {
                        // Données non valides ou argument refusé : paquet sauté.
                        if ret == AVERROR_INVALIDDATA || ret == -EINVAL {
                            continue;
                        }
                        break;
                    }
                }
                (a.av_packet_free)(&mut pkt);
                ret
            }
        }

        /// `media_remux_job_process`.
        fn process(&mut self, progress: &mut dyn FnMut(f32) -> bool) -> bool {
            let a = self.api;
            // SAFETY : contexte de sortie prêt (`init_output`).
            unsafe {
                if (a.avformat_write_header)(self.ofmt, std::ptr::null_mut()) < 0 {
                    return false;
                }
            }
            progress(0.0);
            let ret = self.process_packets(progress);
            let mut success = ret >= 0 || ret == AVERROR_EOF;
            // SAFETY : en-tête écrit.
            if unsafe { (a.av_write_trailer)(self.ofmt) } < 0 {
                success = false;
            }
            progress(100.0);
            success
        }
    }

    impl Drop for Job<'_> {
        /// `media_remux_job_destroy`.
        fn drop(&mut self) {
            let a = self.api;
            // SAFETY : contextes nuls ou alloués par FFmpeg, libérés une fois.
            unsafe {
                (a.avformat_close_input)(&mut self.ifmt);
                if !self.ofmt.is_null() {
                    if !self.no_file() {
                        (a.avio_close)(get::<Ptr>(self.ofmt, FMT_PB));
                    }
                    (a.avformat_free_context)(self.ofmt);
                }
            }
        }
    }

    pub(super) fn remux(
        dir: &Path,
        input: &str,
        output: &str,
        chapters: &[(i64, String)],
        progress: &mut dyn FnMut(f32) -> bool,
    ) -> bool {
        // `media_remux_job_create`.
        if !Path::new(input).exists() || input == output {
            return false;
        }
        let (Ok(cin), Ok(cout)) = (CString::new(input), CString::new(output)) else { return false };
        let Some(api) = Api::load(dir) else { return false };
        let in_size = std::fs::metadata(input).map_or(0, |m| m.len() as i64);
        let mut job =
            Job { api: &api, in_size, ifmt: std::ptr::null_mut(), ofmt: std::ptr::null_mut(), map: Vec::new() };
        if !job.init_input(&cin) || !job.init_output(&cout) {
            return false;
        }
        job.set_chapters(chapters);
        job.process(progress)
    }
}

#[cfg(test)]
mod tests {
    /// Convertit une vraie vidéo avec le FFmpeg d'OBS : lancé à la main
    /// (`OBS_RS_REMUX_IN=fichier cargo test -- --ignored`).
    #[test]
    #[ignore]
    fn conversion_reelle() {
        let Some(input) = std::env::var_os("OBS_RS_REMUX_IN") else { return };
        let dir = std::path::PathBuf::from(std::env::var_os("OBS_RS_FFMPEG_DIR").expect("dossier bin d'OBS"));
        let input = input.to_string_lossy().into_owned();
        let output = std::env::temp_dir().join("obs-rs-remux.mp4");
        let _ = std::fs::remove_file(&output);
        let mut last = -1.0;
        let ok = super::remux(&dir, &input, &output.to_string_lossy(), &mut |p| {
            last = p;
            true
        });
        assert!(ok);
        assert_eq!(last, 100.0);
        assert!(std::fs::metadata(&output).unwrap().len() > 0);
    }
}
