//! File d'images d'une source asynchrone, comme libobs (`obs-source.c`) :
//! `cache_video` et `obs_source_output_video_internal` à l'arrivée,
//! `async_tick` / `get_closest_frame` / `ready_async_frame` à chaque image
//! du rendu. Sans mise en tampon (`async_unbuffered`), la plus récente est
//! montrée ; avec, les images passent au rythme de leurs horodatages.

use obs_platform::yuv::Format;
use std::collections::VecDeque;

/// `MAX_ASYNC_FRAMES`
pub const MAX_ASYNC_FRAMES: usize = 30;
/// `MAX_TS_VAR` (ns)
pub const MAX_TS_VAR: u64 = 2_000_000_000;

/// `enum convert_type` des formats que nos sources livrent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Convert {
    None,
    RgbLimited,
    C420,
    C420Pq,
    Nv12,
    C422,
    Pack422,
    C800,
    P010,
    I010,
}

/// `get_convert_type`
pub fn convert_type(format: Format, full_range: bool, pq: bool) -> Convert {
    match format {
        Format::I420 if pq => Convert::C420Pq,
        Format::I420 => Convert::C420,
        Format::Nv12 => Convert::Nv12,
        Format::I422 => Convert::C422,
        Format::Yvyu | Format::Yuy2 | Format::Uyvy => Convert::Pack422,
        Format::Y800 => Convert::C800,
        Format::P010 => Convert::P010,
        Format::I010 => Convert::I010,
        Format::Rgba | Format::Bgra | Format::Bgrx if full_range => Convert::None,
        Format::Rgba | Format::Bgra | Format::Bgrx => Convert::RgbLimited,
    }
}

/// Ce qui vide le cache quand il change (`async_texture_changed`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    pub width: u32,
    pub height: u32,
    pub convert: Convert,
}

/// `async_frames` et l'horloge de `ready_async_frame`.
pub struct Queue<F> {
    frames: VecDeque<(u64, F)>,
    /// `async_cache_width`, `_height` et le type de conversion du cache
    /// (au départ : 0 × 0, `VIDEO_FORMAT_NONE` en plage partielle).
    cache: Key,
    last_frame_ts: u64,
    last_sys_timestamp: u64,
    /// `async_active`
    active: bool,
}

impl<F> Default for Queue<F> {
    fn default() -> Self {
        Self {
            frames: VecDeque::new(),
            cache: Key { width: 0, height: 0, convert: Convert::RgbLimited },
            last_frame_ts: 0,
            last_sys_timestamp: 0,
            active: false,
        }
    }
}

impl<F> Queue<F> {
    /// `obs_source_output_video(NULL)` : plus d'image, file vidée.
    pub fn clear(&mut self) {
        self.active = false;
        self.last_frame_ts = 0;
        self.frames.clear();
    }

    /// `cache_video` puis la mise en file : une file pleine est vidée et
    /// l'image perdue ; un cache d'une autre taille ou conversion est vidé.
    pub fn push(&mut self, timestamp: u64, key: Key, frame: F) {
        if self.frames.len() >= MAX_ASYNC_FRAMES {
            self.frames.clear();
            self.last_frame_ts = 0;
            return;
        }
        if self.cache != key {
            self.frames.clear();
        }
        self.cache = key;
        self.frames.push_back((timestamp, frame));
        self.active = true;
    }

    /// `async_active`
    pub fn active(&self) -> bool {
        self.active
    }

    /// Images en attente (tests).
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.frames.len()
    }

    /// `async_tick` : l'image retenue pour ce rendu, s'il y en a une
    /// nouvelle (`sys_time` : heure du rendu, en ns).
    pub fn tick(&mut self, sys_time: u64, unbuffered: bool) -> Option<F> {
        let out = self.closest(sys_time, unbuffered);
        self.last_sys_timestamp = sys_time;
        out
    }

    /// `get_closest_frame`
    fn closest(&mut self, sys_time: u64, unbuffered: bool) -> Option<F> {
        if self.frames.is_empty() {
            return None;
        }
        if self.last_frame_ts == 0 || self.ready(sys_time, unbuffered) {
            let (ts, f) = self.frames.pop_front()?;
            if self.last_frame_ts == 0 {
                self.last_frame_ts = ts;
            }
            return Some(f);
        }
        None
    }

    /// `frame_out_of_bounds`
    fn out_of_bounds(&self, ts: u64) -> bool {
        self.last_frame_ts.abs_diff(ts) > MAX_TS_VAR
    }

    /// `ready_async_frame` (arithmétique non signée de l'original).
    fn ready(&mut self, sys_time: u64, unbuffered: bool) -> bool {
        let mut next_ts = self.frames[0].0;
        let sys_offset = sys_time.wrapping_sub(self.last_sys_timestamp);
        let mut frame_time = next_ts;
        let mut have_frame = false;
        if unbuffered {
            while self.frames.len() > 1 {
                self.frames.pop_front();
            }
            self.last_frame_ts = self.frames[0].0;
            return true;
        }
        let mut frame_offset;
        if self.out_of_bounds(frame_time) {
            self.last_frame_ts = next_ts;
            return true;
        } else {
            frame_offset = frame_time.wrapping_sub(self.last_frame_ts);
            self.last_frame_ts = self.last_frame_ts.wrapping_add(sys_offset);
        }
        while self.last_frame_ts > next_ts {
            // Évite de doubler des images pour rien : reste sur la frontière.
            if have_frame && self.last_frame_ts - next_ts < 2_000_000 {
                break;
            }
            if have_frame {
                self.frames.pop_front();
            }
            if self.frames.len() == 1 {
                return true;
            }
            have_frame = true;
            next_ts = self.frames[1].0;
            if next_ts.wrapping_sub(frame_time) > MAX_TS_VAR {
                self.last_frame_ts = next_ts.wrapping_sub(frame_offset);
            }
            frame_time = next_ts;
            frame_offset = frame_time.wrapping_sub(self.last_frame_ts);
        }
        have_frame
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const K: Key = Key { width: 4, height: 4, convert: Convert::Nv12 };
    const MS: u64 = 1_000_000;

    /// Sans tampon : la plus récente à chaque rendu.
    #[test]
    fn sans_tampon_la_plus_recente() {
        let mut q = Queue::default();
        assert_eq!(q.tick(0, true), None);
        q.push(10 * MS, K, 1);
        assert_eq!(q.tick(100 * MS, true), Some(1));
        for (i, ts) in [(2, 20), (3, 30), (4, 40)] {
            q.push(ts * MS, K, i);
        }
        assert_eq!(q.tick(116 * MS, true), Some(4));
        assert_eq!(q.len(), 0);
        assert_eq!(q.tick(132 * MS, true), None);
    }

    /// Avec tampon : une image toutes les 33 ms au rythme des horodatages,
    /// même si elles arrivent d'un coup.
    #[test]
    fn avec_tampon_au_rythme_des_horodatages() {
        let mut q = Queue::default();
        for i in 0..6u64 {
            q.push(1_000 * MS + i * 33 * MS, K, i);
        }
        // Première : prise d'emblée, l'horloge part de son horodatage.
        assert_eq!(q.tick(5_000 * MS, false), Some(0));
        // 16 ms plus tard : pas encore l'heure de la suivante.
        assert_eq!(q.tick(5_016 * MS, false), None);
        // Pile 33 ms après : pas encore (comparaison stricte), une
        // milliseconde de plus : la deuxième.
        assert_eq!(q.tick(5_033 * MS, false), None);
        assert_eq!(q.tick(5_034 * MS, false), Some(1));
        // Un rendu en retard de 70 ms saute à l'image la plus proche.
        assert_eq!(q.tick(5_104 * MS, false), Some(3));
        assert_eq!(q.len(), 2);
    }

    /// Un saut d'horodatage de plus de 2 s : on repart de l'image suivante.
    #[test]
    fn saut_d_horodatage() {
        let mut q = Queue::default();
        q.push(1_000 * MS, K, 0);
        assert_eq!(q.tick(10 * MS, false), Some(0));
        q.push(9_000 * MS, K, 1);
        assert_eq!(q.tick(26 * MS, false), Some(1));
    }

    /// File pleine : vidée, l'image perdue, l'horloge remise à zéro ;
    /// changement de taille ou de conversion : file vidée.
    #[test]
    fn file_pleine_et_cache_change() {
        let mut q = Queue::default();
        for i in 0..MAX_ASYNC_FRAMES as u64 {
            q.push(i * 33 * MS, K, i);
        }
        assert_eq!(q.len(), MAX_ASYNC_FRAMES);
        q.push(999 * MS, K, 99);
        assert_eq!(q.len(), 0);
        q.push(1_000 * MS, K, 1);
        q.push(1_033 * MS, Key { width: 8, ..K }, 2);
        assert_eq!(q.len(), 1);
        assert_eq!(q.tick(0, false), Some(2));
        q.clear();
        assert!(!q.active());
        assert_eq!(convert_type(Format::Yuy2, false, false), convert_type(Format::Uyvy, true, false));
        assert_eq!(convert_type(Format::Bgra, false, false), Convert::RgbLimited);
        assert_eq!(convert_type(Format::I420, false, true), Convert::C420Pq);
    }
}
