//! Changement de fréquence et de canaux du son, comme
//! `audio-resampler-ffmpeg.c` de libobs : `swr_alloc_set_opts2` avec les
//! dispositions d'OBS (4.1 pour cinq canaux), matrice de libobs pour
//! envoyer une source mono sur tous les canaux (sauf le caisson), puis
//! `swr_convert` en float planaire.

use std::path::Path;

/// Rééchantillonneur d'une source, de `(fréquence, canaux)` vers ceux du
/// mélange. Garde son état d'un paquet à l'autre.
pub struct Resampler {
    #[cfg(windows)]
    inner: imp::Ctx,
    out_ch: usize,
}

impl Resampler {
    /// `None` si les DLL de FFmpeg d'OBS manquent ou refusent la
    /// conversion.
    pub fn new(bin_dir: &Path, in_rate: u32, in_ch: usize, out_rate: u32, out_ch: usize) -> Option<Self> {
        #[cfg(windows)]
        {
            let inner = imp::Ctx::new(bin_dir, in_rate, in_ch, out_rate, out_ch)?;
            Some(Self { inner, out_ch })
        }
        #[cfg(not(windows))]
        {
            let _ = (bin_dir, in_rate, in_ch, out_rate, out_ch);
            None
        }
    }

    /// Convertit `frames` échantillons de chaque plan ; rend un tampon par
    /// canal de sortie (ce que `swr_convert` a produit).
    pub fn convert(&mut self, planes: &[&[f32]], frames: usize) -> Vec<Vec<f32>> {
        #[cfg(windows)]
        {
            self.inner.convert(planes, frames, self.out_ch)
        }
        #[cfg(not(windows))]
        {
            let _ = (planes, frames);
            vec![Vec::new(); self.out_ch]
        }
    }
}

#[cfg(windows)]
mod imp {
    use crate::ffmpeg::imp::Lib;
    use std::ffi::{CString, c_char, c_int, c_void};
    use std::path::Path;
    use std::sync::{Mutex, OnceLock};

    type Ptr = *mut c_void;
    /// `AV_SAMPLE_FMT_FLTP`.
    const FLTP: c_int = 8;

    #[allow(non_snake_case)]
    struct Api {
        _libs: [Lib; 2],
        av_channel_layout_from_string: unsafe extern "C" fn(*mut [u64; 3], *const c_char) -> c_int,
        av_channel_layout_uninit: unsafe extern "C" fn(*mut [u64; 3]),
        swr_alloc_set_opts2: unsafe extern "C" fn(
            *mut Ptr,
            *const [u64; 3],
            c_int,
            c_int,
            *const [u64; 3],
            c_int,
            c_int,
            c_int,
            Ptr,
        ) -> c_int,
        swr_set_matrix: unsafe extern "C" fn(Ptr, *const f64, c_int) -> c_int,
        swr_init: unsafe extern "C" fn(Ptr) -> c_int,
        swr_get_delay: unsafe extern "C" fn(Ptr, i64) -> i64,
        swr_convert: unsafe extern "C" fn(Ptr, *const *mut u8, c_int, *const *const u8, c_int) -> c_int,
        swr_free: unsafe extern "C" fn(*mut Ptr),
    }

    // SAFETY : pointeurs de fonctions et modules chargés pour toute la vie
    // du programme ; FFmpeg ne lie pas ces fonctions à un fil.
    unsafe impl Send for Api {}
    unsafe impl Sync for Api {}

    impl Api {
        fn load(dir: &Path) -> Option<Self> {
            let avutil = Lib::open(&dir.join("avutil-60.dll"))?;
            let swr = Lib::open(&dir.join("swresample-6.dll"))?;
            let sym = |l: &Lib, n: &str| l.sym(&CString::new(n).ok()?);
            macro_rules! f {
                ($l:expr, $n:literal, $t:ty) => {
                    // SAFETY : signature publique de FFmpeg 8 pour ce symbole.
                    unsafe { std::mem::transmute::<*mut c_void, $t>(sym($l, $n)?) }
                };
            }
            let api = Self {
                av_channel_layout_from_string: f!(
                    &avutil,
                    "av_channel_layout_from_string",
                    unsafe extern "C" fn(*mut [u64; 3], *const c_char) -> c_int
                ),
                av_channel_layout_uninit: f!(&avutil, "av_channel_layout_uninit", unsafe extern "C" fn(*mut [u64; 3])),
                swr_alloc_set_opts2: f!(
                    &swr,
                    "swr_alloc_set_opts2",
                    unsafe extern "C" fn(
                        *mut Ptr,
                        *const [u64; 3],
                        c_int,
                        c_int,
                        *const [u64; 3],
                        c_int,
                        c_int,
                        c_int,
                        Ptr,
                    ) -> c_int
                ),
                swr_set_matrix: f!(&swr, "swr_set_matrix", unsafe extern "C" fn(Ptr, *const f64, c_int) -> c_int),
                swr_init: f!(&swr, "swr_init", unsafe extern "C" fn(Ptr) -> c_int),
                swr_get_delay: f!(&swr, "swr_get_delay", unsafe extern "C" fn(Ptr, i64) -> i64),
                swr_convert: f!(
                    &swr,
                    "swr_convert",
                    unsafe extern "C" fn(Ptr, *const *mut u8, c_int, *const *const u8, c_int) -> c_int
                ),
                swr_free: f!(&swr, "swr_free", unsafe extern "C" fn(*mut Ptr)),
                _libs: [swr, avutil],
            };
            Some(api)
        }
    }

    fn api(dir: &Path) -> Option<&'static Api> {
        static APIS: OnceLock<Mutex<Vec<(std::path::PathBuf, &'static Api)>>> = OnceLock::new();
        let mut v = APIS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, a)) = v.iter().find(|(d, _)| d == dir) {
            return Some(a);
        }
        let a: &'static Api = Box::leak(Box::new(Api::load(dir)?));
        v.push((dir.to_path_buf(), a));
        Some(a)
    }

    pub(super) struct Ctx {
        api: &'static Api,
        swr: Ptr,
        in_rate: i64,
        out_rate: i64,
        out: Vec<Vec<f32>>,
    }

    // SAFETY : le contexte n'est utilisé que par son propriétaire.
    unsafe impl Send for Ctx {}

    /// Matrice de `audio_resampler_create` pour une source mono.
    const MONO_UPMIX: [[f64; 8]; 8] = [
        [1., 0., 0., 0., 0., 0., 0., 0.],
        [1., 1., 0., 0., 0., 0., 0., 0.],
        [1., 1., 0., 0., 0., 0., 0., 0.],
        [1., 1., 1., 1., 0., 0., 0., 0.],
        [1., 1., 1., 0., 1., 0., 0., 0.],
        [1., 1., 1., 1., 1., 1., 0., 0.],
        [1., 1., 1., 0., 1., 1., 1., 0.],
        [1., 1., 1., 0., 1., 1., 1., 1.],
    ];

    impl Ctx {
        pub(super) fn new(dir: &Path, in_rate: u32, in_ch: usize, out_rate: u32, out_ch: usize) -> Option<Self> {
            let api = api(dir)?;
            if !(1..=8).contains(&in_ch) || !(1..=8).contains(&out_ch) || in_rate == 0 || out_rate == 0 {
                return None;
            }
            let layout = |ch: usize| -> Option<[u64; 3]> {
                let mut l = [0u64; 3];
                let name = CString::new(crate::encode::layout_name(ch as u32)).ok()?;
                // SAFETY : `l` a la taille d'un AVChannelLayout (24 octets).
                (unsafe { (api.av_channel_layout_from_string)(&mut l, name.as_ptr()) } == 0).then_some(l)
            };
            let (mut li, mut lo) = (layout(in_ch)?, layout(out_ch)?);
            let mut swr: Ptr = std::ptr::null_mut();
            // SAFETY : dispositions valides, contexte libéré en cas d'échec.
            let ok = unsafe {
                let r = (api.swr_alloc_set_opts2)(
                    &mut swr,
                    &lo,
                    FLTP,
                    out_rate as c_int,
                    &li,
                    FLTP,
                    in_rate as c_int,
                    0,
                    std::ptr::null_mut(),
                );
                (api.av_channel_layout_uninit)(&mut li);
                (api.av_channel_layout_uninit)(&mut lo);
                if r < 0 || swr.is_null() {
                    false
                } else {
                    if in_ch == 1 && out_ch > 1 {
                        (api.swr_set_matrix)(swr, MONO_UPMIX[out_ch - 1].as_ptr(), 1);
                    }
                    (api.swr_init)(swr) == 0
                }
            };
            if !ok {
                if !swr.is_null() {
                    // SAFETY : contexte alloué par swr_alloc_set_opts2.
                    unsafe { (api.swr_free)(&mut swr) };
                }
                return None;
            }
            Some(Self { api, swr, in_rate: i64::from(in_rate), out_rate: i64::from(out_rate), out: vec![] })
        }

        pub(super) fn convert(&mut self, planes: &[&[f32]], frames: usize, out_ch: usize) -> Vec<Vec<f32>> {
            let frames = planes.iter().map(|p| p.len()).min().unwrap_or(0).min(frames);
            // `audio_resampler_resample` : place pour le retard + l'entrée.
            // SAFETY : contexte initialisé.
            let delay = unsafe { (self.api.swr_get_delay)(self.swr, self.in_rate) };
            let est = ((delay + frames as i64) * self.out_rate + self.in_rate - 1) / self.in_rate;
            let est = est.max(0) as usize + 1;
            self.out.resize(out_ch, Vec::new());
            for o in &mut self.out {
                o.resize(est, 0.0);
            }
            let outs: Vec<*mut u8> = self.out.iter_mut().map(|o| o.as_mut_ptr().cast()).collect();
            let ins: Vec<*const u8> = planes.iter().map(|p| p.as_ptr().cast()).collect();
            // SAFETY : un tampon de `est` flottants par canal de sortie, un
            // plan d'au moins `frames` flottants par canal d'entrée.
            let n =
                unsafe { (self.api.swr_convert)(self.swr, outs.as_ptr(), est as c_int, ins.as_ptr(), frames as c_int) };
            let n = n.max(0) as usize;
            self.out.iter().map(|o| o[..n].to_vec()).collect()
        }
    }

    impl Drop for Ctx {
        fn drop(&mut self) {
            // SAFETY : contexte alloué par swr_alloc_set_opts2.
            unsafe { (self.api.swr_free)(&mut self.swr) };
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn bin() -> Option<std::path::PathBuf> {
        let p = std::path::PathBuf::from(r"C:\Program Files\obs-studio\bin\64bit");
        p.join("swresample-6.dll").is_file().then_some(p)
    }

    #[test]
    fn frequence_et_mono_comme_libobs() {
        let Some(bin) = bin() else { return };
        // 44,1 kHz mono → 48 kHz stéréo : le mono va à gain 1 sur les deux
        // canaux (matrice de libobs), la durée est gardée.
        let mut r = Resampler::new(&bin, 44100, 1, 48000, 2).unwrap();
        let sine: Vec<f32> =
            (0..44100).map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 44100.0).sin() * 0.5).collect();
        let mut total = 0;
        let mut peak = [0f32; 2];
        for chunk in sine.chunks(441) {
            let out = r.convert(&[chunk], chunk.len());
            assert_eq!(out.len(), 2);
            total += out[0].len();
            for c in 0..2 {
                peak[c] = out[c].iter().fold(peak[c], |m, s| m.max(s.abs()));
            }
        }
        assert!((47900..=48000).contains(&total), "{total}");
        assert!((peak[0] - 0.5).abs() < 0.02 && (peak[1] - 0.5).abs() < 0.02, "{peak:?}");
        // 5.1 → stéréo : réduction de FFmpeg, rien n'est perdu.
        let mut r = Resampler::new(&bin, 48000, 6, 48000, 2).unwrap();
        let ones = vec![0.1f32; 480];
        let planes: Vec<&[f32]> = (0..6).map(|_| ones.as_slice()).collect();
        let out = r.convert(&planes, 480);
        assert_eq!(out[0].len(), 480);
        assert!(out[0][100] > 0.1, "{}", out[0][100]);
    }
}
