//! Mesures de diffusion (« Broadcast Performance Metrics », `shared/bpm`)
//! que la vidéo multipiste met dans chaque image clé : trois SEI (H.264,
//! HEVC) ou OBU (AV1) avec les heures de l'image et les compteurs du rendu,
//! du réseau et de l'encodeur depuis l'image clé précédente.

use crate::caption_sei::{Codec, escape, uleb128};
use chrono::{DateTime, SecondsFormat, Utc};

/// `sei_type_user_data_unregistered`.
const SEI_UNREGISTERED: u8 = 5;
/// `METADATA_TYPE_USER_PRIVATE_6`, `OBS_OBU_METADATA`.
const METADATA_PRIVATE_6: u8 = 6;
const OBU_METADATA: u8 = 5;
const TS_UUID: [u8; 16] =
    [0x0a, 0xec, 0xff, 0xe7, 0x52, 0x72, 0x4e, 0x2f, 0xa6, 0x2f, 0xd1, 0x9c, 0xd6, 0x1a, 0x93, 0xb5];
const SM_UUID: [u8; 16] =
    [0xca, 0x60, 0xe7, 0x1c, 0x6a, 0x8b, 0x43, 0x88, 0xa3, 0x77, 0x15, 0x1d, 0xf7, 0xbf, 0x8a, 0xc2];
const ERM_UUID: [u8; 16] =
    [0xf1, 0xfb, 0xc1, 0xd5, 0x10, 0x1e, 0x4f, 0xb5, 0xa6, 0x1e, 0xb8, 0xce, 0x3c, 0x07, 0xb8, 0xc0];
/// `BPM_TS_RFC3339`.
const RFC3339: u8 = 1;
/// `bpm_ts_event_tag`.
const CTS: u8 = 1;
const FER: u8 = 2;
const FERC: u8 = 3;
const PIR: u8 = 4;

/// Heures d'une image (`encoder_packet_time`).
#[derive(Clone, Copy, Debug)]
pub struct Times {
    /// Composition.
    pub cts: DateTime<Utc>,
    /// Demande d'encodage.
    pub fer: DateTime<Utc>,
    /// Encodage terminé.
    pub ferc: DateTime<Utc>,
    /// Mise en file d'envoi.
    pub pir: DateTime<Utc>,
}

/// Compteurs depuis le début de la diffusion.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Counters {
    pub rendered: u32,
    pub lagged: u32,
    pub dropped: u32,
    pub output: u32,
    pub input: u32,
    pub skipped: u32,
    pub encoded: u32,
}

impl Counters {
    fn list(&self) -> [u32; 7] {
        [self.rendered, self.lagged, self.dropped, self.output, self.input, self.skipped, self.encoded]
    }
}

/// Mesures d'une piste vidéo (`metrics_data`).
#[derive(Default)]
pub struct Metrics {
    last: Counters,
}

fn stamp(out: &mut Vec<u8>, tag: u8, t: DateTime<Utc>) {
    out.extend_from_slice(&[RFC3339, tag]);
    out.extend_from_slice(t.to_rfc3339_opts(SecondsFormat::Millis, true).as_bytes());
    out.push(0);
}

impl Metrics {
    /// Les trois messages (`bpm_ts_sei_render`, `bpm_sm_…`, `bpm_erm_…`).
    fn messages(&mut self, t: &Times, now: Counters, first: bool) -> [Vec<u8>; 3] {
        let (a, b) = (now.list(), self.last.list());
        let diff: [u32; 7] = std::array::from_fn(|i| if first { 0 } else { a[i].wrapping_sub(b[i]) });
        self.last = now;
        let mut times = vec![(CTS, t.cts)];
        if t.fer > t.cts {
            times.push((FER, t.fer));
            if t.ferc > t.fer {
                times.push((FERC, t.ferc));
            }
        }
        times.push((PIR, t.pir));
        let mut ts = TS_UUID.to_vec();
        ts.push(times.len() as u8 - 1);
        for (tag, at) in times {
            stamp(&mut ts, tag, at);
        }
        let counters = |uuid: &[u8; 16], list: &[u32]| {
            let mut m = uuid.to_vec();
            m.push(0);
            stamp(&mut m, PIR, t.pir);
            m.push(list.len() as u8 - 1);
            for (i, v) in list.iter().enumerate() {
                m.push(i as u8 + 1);
                m.extend_from_slice(&v.to_be_bytes());
            }
            m
        };
        [ts, counters(&SM_UUID, &diff[..4]), counters(&ERM_UUID, &diff[4..])]
    }

    /// `bpm_inject` : mesures ajoutées à une image clé. `first` : première
    /// image de la diffusion (compteurs à zéro).
    pub fn inject(&mut self, data: &mut Vec<u8>, codec: Codec, t: &Times, now: Counters, first: bool) {
        const START: [u8; 4] = [0, 0, 0, 1];
        let mut header = [0u8; 2];
        if codec == Codec::Hevc {
            let at = if data.starts_with(&START[1..]) {
                3
            } else if data.starts_with(&START) {
                4
            } else {
                return;
            };
            let Some(h) = data.get(at..at + 2) else { return };
            header = [(40 << 1) | (h[0] & 1), h[1]];
        }
        for m in self.messages(t, now, first) {
            match codec {
                Codec::Avc => {
                    data.extend_from_slice(&START);
                    data.push(6);
                    sei(data, &m);
                }
                Codec::Hevc => {
                    data.extend_from_slice(&START[1..]);
                    data.extend_from_slice(&header);
                    sei(data, &m);
                }
                Codec::Av1 => {
                    data.push((OBU_METADATA << 3) | (1 << 1));
                    uleb128(1 + m.len() as u64 + 1, data);
                    data.push(METADATA_PRIVATE_6);
                    data.extend_from_slice(&m);
                    data.push(0x80);
                }
                Codec::Other => {}
            }
        }
    }
}

/// `sei_render` d'un message, sans l'octet de type de l'unité NAL.
fn sei(out: &mut Vec<u8>, m: &[u8]) {
    out.push(SEI_UNREGISTERED);
    let mut size = m.len();
    while size >= 255 {
        out.push(255);
        size -= 255;
    }
    out.push(size as u8);
    escape(out, m);
    out.push(0x80);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn times() -> Times {
        let t = DateTime::parse_from_rfc3339("2026-12-11T12:26:03.591Z").unwrap().to_utc();
        let ms = chrono::Duration::milliseconds;
        Times { cts: t, fer: t + ms(2), ferc: t + ms(9), pir: t + ms(10) }
    }

    #[test]
    fn messages_comme_obs() {
        let mut m = Metrics::default();
        let c = Counters { rendered: 60, lagged: 1, dropped: 2, output: 120, input: 60, skipped: 0, encoded: 58 };
        let [ts, sm, _] = m.messages(&times(), c, true);
        assert_eq!(ts[..16], TS_UUID);
        assert_eq!(ts[16], 3);
        assert_eq!(&ts[17..19], [RFC3339, CTS]);
        assert_eq!(&ts[19..44], b"2026-12-11T12:26:03.591Z\0");
        // Première image : compteurs à zéro.
        let tail = &sm[16 + 1 + 2 + 25..];
        assert_eq!(tail, [3, 1, 0, 0, 0, 0, 2, 0, 0, 0, 0, 3, 0, 0, 0, 0, 4, 0, 0, 0, 0]);
        let c2 = Counters { rendered: 180, output: 360, encoded: 178, ..c };
        let [_, sm, erm] = m.messages(&times(), c2, false);
        let tail = &sm[16 + 1 + 2 + 25..];
        assert_eq!(tail, [3, 1, 0, 0, 0, 120, 2, 0, 0, 0, 0, 3, 0, 0, 0, 0, 4, 0, 0, 0, 240]);
        assert_eq!(erm[16 + 1 + 2 + 25..][..6], [2, 1, 0, 0, 0, 0]);
        // Heures dans le désordre : celles de l'encodage ne sont pas dites.
        let t = Times { fer: times().cts, ..times() };
        assert_eq!(m.messages(&t, c2, false)[0][16], 1);
    }

    #[test]
    fn dans_chaque_codec() {
        let add = |codec, start: &[u8]| {
            let mut d = start.to_vec();
            Metrics::default().inject(&mut d, codec, &times(), Counters::default(), true);
            d[start.len()..].to_vec()
        };
        let avc = add(Codec::Avc, &[0, 0, 0, 1, 0x65]);
        assert_eq!(avc[..6], [0, 0, 0, 1, 6, 5]);
        assert_eq!(avc.windows(5).filter(|w| *w == [0, 0, 0, 1, 6]).count(), 3);
        let hevc = add(Codec::Hevc, &[0, 0, 1, 0x40, 0x01]);
        assert_eq!(hevc[..6], [0, 0, 1, 0x50, 1, 5]);
        let av1 = add(Codec::Av1, &[0x12, 0]);
        assert_eq!(av1[0], 0x2A);
        assert!(add(Codec::Other, &[1]).is_empty());
        assert!(add(Codec::Hevc, &[9, 9, 9]).is_empty());
    }
}
