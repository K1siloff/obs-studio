//! Plusieurs pistes vidéo dans une diffusion (vidéo multipiste) : remise
//! en ordre des paquets de tous les encodeurs, et images rendues à la
//! taille de chaque qualité, envoyées ensemble ou pas du tout.

use obs_platform::encode::Packet;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// Paquets de plusieurs encodeurs rendus dans l'ordre de leur `dts`
/// (`send_interleaved`) : un paquet sort quand toutes les pistes vidéo
/// encore en cours l'ont atteint.
pub struct Merge {
    /// Dernier `dts` reçu de chaque piste vidéo (flux, µs).
    marks: Vec<(usize, i64)>,
    waiting: Vec<Packet>,
}

impl Merge {
    /// `videos` : numéros de flux des pistes vidéo.
    pub fn new(videos: &[usize]) -> Self {
        Self { marks: videos.iter().map(|&s| (s, i64::MIN)).collect(), waiting: Vec::new() }
    }

    /// Ajoute un paquet ; rend ceux qui peuvent partir.
    pub fn push(&mut self, p: Packet) -> Vec<Packet> {
        // Une seule piste : rien à ordonner.
        if self.marks.len() < 2 {
            return vec![p];
        }
        if p.video
            && let Some(m) = self.marks.iter_mut().find(|m| m.0 == p.stream)
        {
            m.1 = p.dts_usec();
        }
        self.waiting.push(p);
        self.ready()
    }

    /// Piste terminée : elle n'est plus attendue.
    pub fn done(&mut self, stream: usize) -> Vec<Packet> {
        if let Some(m) = self.marks.iter_mut().find(|m| m.0 == stream) {
            m.1 = i64::MAX;
        }
        self.ready()
    }

    fn ready(&mut self) -> Vec<Packet> {
        let until = self.marks.iter().map(|m| m.1).min().unwrap_or(i64::MAX);
        let (mut out, keep): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.waiting).into_iter().partition(|p| p.dts_usec() <= until);
        self.waiting = keep;
        out.sort_by_key(|p| (p.dts_usec(), p.stream));
        out
    }
}

/// Image d'une qualité.
enum Slot<R> {
    /// Cette qualité ne prend pas ce rang (`divisor`).
    Skip,
    /// Image précédente répétée.
    Dup,
    /// Relecture en cours.
    Read(R),
    Done(Arc<Vec<u8>>),
}

struct Set<R> {
    rank: i64,
    slots: Vec<Slot<R>>,
}

/// Images des qualités, rang par rang (`FramePump` à plusieurs tailles).
pub struct MultiPump<R> {
    divisors: Vec<u32>,
    next: i64,
    pending: VecDeque<Set<R>>,
    last: Vec<Option<Arc<Vec<u8>>>>,
}

impl<R> MultiPump<R> {
    pub fn new(divisors: Vec<u32>) -> Self {
        let last = vec![None; divisors.len()];
        Self { divisors, next: 0, pending: VecDeque::new(), last }
    }

    /// La qualité `i` prend-elle ce rang ?
    pub fn takes(&self, i: usize, rank: i64) -> bool {
        rank % i64::from(self.divisors[i].max(1)) == 0
    }

    /// Rang de l'image à rendre maintenant, s'il y en a une.
    pub fn due(&mut self, elapsed: Duration, fps: (u32, u32), lagged: &AtomicU64) -> Option<i64> {
        let due = (elapsed.as_secs_f64() * f64::from(fps.0) / f64::from(fps.1.max(1))) as i64;
        if due < self.next {
            return None;
        }
        // Échéances manquées : l'image précédente est répétée.
        for rank in self.next..due {
            let slots =
                (0..self.divisors.len()).map(|i| if self.takes(i, rank) { Slot::Dup } else { Slot::Skip }).collect();
            self.pending.push_back(Set { rank, slots });
            lagged.fetch_add(1, Ordering::Relaxed);
        }
        self.next = due + 1;
        Some(due)
    }

    /// Images rendues au rang `rank` (une par qualité qui le prend).
    pub fn push(&mut self, frames: Vec<Option<R>>, rank: i64) {
        let slots = frames.into_iter().map(|f| f.map_or(Slot::Skip, Slot::Read)).collect();
        self.pending.push_back(Set { rank, slots });
    }

    /// Rend les rangs relus, dans l'ordre. `send` reçoit toutes les images
    /// d'un rang (avec leur `pts` dans leur piste) ; faux : rang perdu pour
    /// toutes les qualités, qui gardent ainsi leurs images clés alignées.
    pub fn flush(
        &mut self,
        read: impl Fn(&R, bool) -> Option<Arc<Vec<u8>>>,
        wait: bool,
        mut send: impl FnMut(Vec<(usize, Arc<Vec<u8>>, i64)>) -> bool,
        skipped: &AtomicU64,
    ) {
        while let Some(set) = self.pending.front_mut() {
            for s in &mut set.slots {
                if let Slot::Read(r) = s {
                    match read(r, wait) {
                        Some(img) => *s = Slot::Done(img),
                        None => return,
                    }
                }
            }
            let Some(set) = self.pending.pop_front() else { return };
            let mut out = Vec::new();
            let mut whole = true;
            for (i, s) in set.slots.into_iter().enumerate() {
                let img = match s {
                    Slot::Done(img) => {
                        self.last[i] = Some(img.clone());
                        img
                    }
                    Slot::Dup => match &self.last[i] {
                        Some(img) => img.clone(),
                        None => {
                            whole = false;
                            break;
                        }
                    },
                    Slot::Read(_) | Slot::Skip => continue,
                };
                out.push((i, img, set.rank / i64::from(self.divisors[i].max(1))));
            }
            if whole && !out.is_empty() && !send(out) {
                skipped.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkt(stream: usize, video: bool, dts: i64) -> Packet {
        Packet { stream, data: Vec::new(), pts: dts, dts, duration: 0, key: false, video, priority: 0, tb: (1, 1000) }
    }

    #[test]
    fn paquets_en_ordre() {
        let mut m = Merge::new(&[0, 2]);
        let got = |v: Vec<Packet>| v.iter().map(|p| (p.stream, p.dts)).collect::<Vec<_>>();
        assert!(m.push(pkt(0, true, 0)).is_empty());
        assert!(m.push(pkt(1, false, 5)).is_empty());
        assert!(m.push(pkt(0, true, 33)).is_empty());
        assert_eq!(got(m.push(pkt(2, true, 0))), [(0, 0), (2, 0)]);
        assert_eq!(got(m.push(pkt(2, true, 33))), [(1, 5), (0, 33), (2, 33)]);
        assert!(m.push(pkt(0, true, 66)).is_empty());
        assert_eq!(got(m.done(2)), [(0, 66)]);
        // Une seule piste : tout passe.
        assert_eq!(got(Merge::new(&[0]).push(pkt(0, true, 9))), [(0, 9)]);
    }

    #[test]
    fn rangs_complets_seulement() {
        let lag = AtomicU64::new(0);
        let mut p: MultiPump<u8> = MultiPump::new(vec![1, 2]);
        assert_eq!(p.due(Duration::ZERO, (10, 1), &lag), Some(0));
        p.push(vec![Some(1), Some(2)], 0);
        // Rang 1 manqué, rang 2 rendu.
        assert_eq!(p.due(Duration::from_millis(210), (10, 1), &lag), Some(2));
        assert_eq!(lag.load(Ordering::Relaxed), 1);
        assert!(!p.takes(1, 1) && p.takes(1, 2));
        p.push(vec![Some(3), Some(4)], 2);
        let skipped = AtomicU64::new(0);
        let mut got = Vec::new();
        // La qualité 2 du rang 2 n'est pas encore relue.
        p.flush(
            |r, _| (*r != 4).then(|| Arc::new(vec![*r])),
            false,
            |s| {
                got.push(s);
                true
            },
            &skipped,
        );
        #[allow(clippy::type_complexity)]
        let flat = |g: &Vec<Vec<(usize, Arc<Vec<u8>>, i64)>>| {
            g.iter().map(|s| s.iter().map(|(i, d, t)| (*i, d[0], *t)).collect::<Vec<_>>()).collect::<Vec<_>>()
        };
        assert_eq!(flat(&got), [vec![(0, 1, 0), (1, 2, 0)], vec![(0, 1, 1)]]);
        got.clear();
        p.flush(
            |r, _| Some(Arc::new(vec![*r])),
            true,
            |s| {
                got.push(s);
                false
            },
            &skipped,
        );
        assert_eq!(flat(&got), [vec![(0, 3, 2), (1, 4, 1)]]);
        assert_eq!(skipped.load(Ordering::Relaxed), 1);
    }
}
