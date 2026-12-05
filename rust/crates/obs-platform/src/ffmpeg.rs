//! Formats et encodeurs de la bibliothèque FFmpeg livrée avec OBS, lus
//! comme le fait sa page Sortie (`GetSupportedFormats`, `GetFormatCodecs`,
//! `FFmpegFormat::GetDefaultEncoder`) : les mêmes DLL (`avformat-NN.dll`,
//! `avcodec-NN.dll` de `bin/64bit`), donc exactement les mêmes listes.
//!
//! Seuls les champs publics stables de l'ABI de FFmpeg sont lus (début
//! d'`AVOutputFormat` et d'`AVCodec`), pour les versions majeures dont la
//! disposition est connue ; les chaînes sont copiées puis les DLL libérées.

/// Un encodeur (`FFmpegCodec`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FfCodec {
    pub name: String,
    pub long_name: Option<String>,
    /// `AVCodecID`.
    pub id: i32,
    /// Vidéo (sinon audio).
    pub video: bool,
}

/// Un format de sortie (`FFmpegFormat`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FfFormat {
    pub name: String,
    pub long_name: Option<String>,
    pub mime_type: Option<String>,
    pub extensions: Option<String>,
    /// Codecs par défaut (`AV_CODEC_ID_NONE` = 0 : pas de piste).
    pub audio_codec: i32,
    pub video_codec: i32,
    /// Encodeurs dont le codec a une étiquette dans ce format
    /// (`av_codec_get_tag`), en indices de [`FfInfo::encoders`].
    pub compatible: Vec<usize>,
    /// `GetDefaultEncoder` : audio puis vidéo.
    pub default_audio: Option<FfCodec>,
    pub default_video: Option<FfCodec>,
}

impl FfFormat {
    pub fn has_audio(&self) -> bool {
        self.audio_codec != 0
    }

    pub fn has_video(&self) -> bool {
        self.video_codec != 0
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FfInfo {
    pub formats: Vec<FfFormat>,
    /// Encodeurs audio et vidéo, dans l'ordre d'`av_codec_iterate`.
    pub encoders: Vec<FfCodec>,
}

#[cfg(windows)]
pub(crate) mod imp {
    use super::{FfCodec, FfFormat, FfInfo};
    use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
    use std::path::Path;

    type Handle = *mut c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryExW(name: *const u16, file: Handle, flags: u32) -> Handle;
        fn GetProcAddress(module: Handle, name: *const c_char) -> *mut c_void;
        fn FreeLibrary(module: Handle) -> i32;
    }

    const LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR: u32 = 0x0000_0100;
    const LOAD_LIBRARY_SEARCH_DEFAULT_DIRS: u32 = 0x0000_1000;

    /// Début public d'`AVOutputFormat` (identique de FFmpeg 6 à 8).
    #[repr(C)]
    struct AvOutputFormat {
        name: *const c_char,
        long_name: *const c_char,
        mime_type: *const c_char,
        extensions: *const c_char,
        audio_codec: c_int,
        video_codec: c_int,
        subtitle_codec: c_int,
        flags: c_int,
        codec_tag: *const *const c_void,
    }

    /// Début public d'`AVCodec`.
    #[repr(C)]
    struct AvCodec {
        name: *const c_char,
        long_name: *const c_char,
        kind: c_int,
        id: c_int,
    }

    const AVMEDIA_TYPE_VIDEO: c_int = 0;
    const AVMEDIA_TYPE_AUDIO: c_int = 1;

    type Iterate<T> = unsafe extern "C" fn(*mut *mut c_void) -> *const T;
    type IsEncoder = unsafe extern "C" fn(*const AvCodec) -> c_int;
    type GetTag = unsafe extern "C" fn(*const *const c_void, c_int) -> c_uint;
    type FindEncoder = unsafe extern "C" fn(c_int) -> *const AvCodec;

    pub(crate) struct Lib(Handle);

    impl Lib {
        pub(crate) fn open(path: &Path) -> Option<Self> {
            use std::os::windows::ffi::OsStrExt;
            let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            // SAFETY : chemin terminé par un zéro ; les dépendances sont
            // cherchées dans le dossier de la DLL (celui d'OBS).
            let h = unsafe {
                LoadLibraryExW(
                    wide.as_ptr(),
                    std::ptr::null_mut(),
                    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
                )
            };
            (!h.is_null()).then_some(Self(h))
        }

        /// Adresse d'une fonction exportée.
        pub(crate) fn sym(&self, name: &CStr) -> Option<*mut c_void> {
            // SAFETY : module chargé, nom terminé par un zéro.
            let p = unsafe { GetProcAddress(self.0, name.as_ptr()) };
            (!p.is_null()).then_some(p)
        }
    }

    impl Drop for Lib {
        fn drop(&mut self) {
            // SAFETY : module chargé par `open`, libéré une seule fois.
            unsafe { FreeLibrary(self.0) };
        }
    }

    /// Chaîne C copiée (`None` pour un pointeur nul).
    ///
    /// # Safety
    /// `p` est nul ou pointe sur une chaîne terminée par un zéro.
    unsafe fn text(p: *const c_char) -> Option<String> {
        // SAFETY : garanti par l'appelant.
        (!p.is_null()).then(|| unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
    }

    /// # Safety
    /// `c` pointe sur un `AVCodec` de la bibliothèque chargée.
    unsafe fn codec(c: *const AvCodec) -> Option<FfCodec> {
        // SAFETY : garanti par l'appelant.
        let c = unsafe { &*c };
        let video = match c.kind {
            AVMEDIA_TYPE_VIDEO => true,
            AVMEDIA_TYPE_AUDIO => false,
            _ => return None,
        };
        // SAFETY : champs de chaînes d'un `AVCodec` valide.
        Some(FfCodec { name: unsafe { text(c.name) }?, long_name: unsafe { text(c.long_name) }, id: c.id, video })
    }

    pub fn probe(bin_dir: &Path) -> Option<FfInfo> {
        // Versions majeures dont la disposition est connue (FFmpeg 8, 7, 6).
        let (fmt, cdc) = [("62", "62"), ("61", "61"), ("60", "60")].into_iter().find_map(|(f, c)| {
            let fmt = bin_dir.join(format!("avformat-{f}.dll"));
            let cdc = bin_dir.join(format!("avcodec-{c}.dll"));
            (fmt.is_file() && cdc.is_file()).then_some((fmt, cdc))
        })?;
        let avcodec = Lib::open(&cdc)?;
        let avformat = Lib::open(&fmt)?;
        // SAFETY : signatures publiques de FFmpeg pour ces symboles.
        let (muxer_iterate, codec_iterate, is_encoder, get_tag, find_encoder) = unsafe {
            (
                std::mem::transmute::<*mut c_void, Iterate<AvOutputFormat>>(avformat.sym(c"av_muxer_iterate")?),
                std::mem::transmute::<*mut c_void, Iterate<AvCodec>>(avcodec.sym(c"av_codec_iterate")?),
                std::mem::transmute::<*mut c_void, IsEncoder>(avcodec.sym(c"av_codec_is_encoder")?),
                std::mem::transmute::<*mut c_void, GetTag>(avformat.sym(c"av_codec_get_tag")?),
                std::mem::transmute::<*mut c_void, FindEncoder>(avcodec.sym(c"avcodec_find_encoder")?),
            )
        };

        let mut encoders = Vec::new();
        let mut it: *mut c_void = std::ptr::null_mut();
        loop {
            // SAFETY : itérateur opaque de FFmpeg, parti de nul.
            let c = unsafe { codec_iterate(&mut it) };
            if c.is_null() {
                break;
            }
            // SAFETY : `c` vient d'`av_codec_iterate`.
            if unsafe { is_encoder(c) } != 0
                && let Some(c) = unsafe { codec(c) }
            {
                encoders.push(c);
            }
        }

        let default = |id: c_int, fmt_name: &str, video: bool| -> Option<FfCodec> {
            if id == 0 {
                return None;
            }
            // SAFETY : identifiant de codec quelconque, résultat nul ou valide.
            let c = unsafe { find_encoder(id) };
            // SAFETY : `c` vient d'`avcodec_find_encoder`.
            if !c.is_null()
                && let Some(c) = unsafe { codec(c) }
            {
                return Some(c);
            }
            // Repli d'OBS : le nom du format sert de nom d'encodeur.
            Some(FfCodec { name: fmt_name.to_owned(), long_name: None, id, video })
        };

        let mut formats = Vec::new();
        let mut it: *mut c_void = std::ptr::null_mut();
        loop {
            // SAFETY : itérateur opaque de FFmpeg, parti de nul.
            let f = unsafe { muxer_iterate(&mut it) };
            if f.is_null() {
                break;
            }
            // SAFETY : `f` vient d'`av_muxer_iterate`.
            let f = unsafe { &*f };
            // SAFETY : champs de chaînes d'un `AVOutputFormat` valide.
            let Some(name) = (unsafe { text(f.name) }) else { continue };
            let compatible = encoders
                .iter()
                .enumerate()
                // SAFETY : table d'étiquettes du format (ou nulle).
                .filter(|(_, e)| unsafe { get_tag(f.codec_tag, e.id) } != 0)
                .map(|(i, _)| i)
                .collect();
            formats.push(FfFormat {
                default_audio: default(f.audio_codec, &name, false),
                default_video: default(f.video_codec, &name, true),
                // SAFETY : comme ci-dessus.
                long_name: unsafe { text(f.long_name) },
                mime_type: unsafe { text(f.mime_type) },
                extensions: unsafe { text(f.extensions) },
                audio_codec: f.audio_codec,
                video_codec: f.video_codec,
                compatible,
                name,
            });
        }
        drop(avformat);
        drop(avcodec);
        Some(FfInfo { formats, encoders })
    }
}

/// Formats et encodeurs de FFmpeg trouvés dans `bin_dir` (dossier
/// `bin/64bit` d'OBS) ; `None` sans bibliothèque utilisable.
pub fn probe(bin_dir: &std::path::Path) -> Option<FfInfo> {
    #[cfg(windows)]
    {
        imp::probe(bin_dir)
    }
    #[cfg(not(windows))]
    {
        let _ = bin_dir;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sur une machine où OBS est installé : les listes de sa page Sortie.
    #[test]
    fn listes_de_ffmpeg_d_obs() {
        let dir = std::path::Path::new(r"C:\Program Files\obs-studio\bin\64bit");
        if !dir.join("avformat-62.dll").is_file() && !dir.join("avformat-61.dll").is_file() {
            return;
        }
        let info = probe(dir).expect("FFmpeg d'OBS lisible");
        let mkv = info.formats.iter().find(|f| f.name == "matroska").expect("matroska");
        assert!(mkv.has_audio() && mkv.has_video());
        assert_eq!(mkv.extensions.as_deref(), Some("mkv"));
        let mp4 = info.formats.iter().find(|f| f.name == "mp4").expect("mp4");
        assert_eq!(mp4.mime_type.as_deref(), Some("video/mp4"));
        let aac = info.encoders.iter().position(|e| e.name == "aac").expect("encodeur aac");
        assert!(!info.encoders[aac].video && mp4.compatible.contains(&aac));
        assert_eq!(mp4.default_audio.as_ref().map(|c| c.name.as_str()), Some("aac"));
        assert!(info.encoders.iter().any(|e| e.video));
    }
}
