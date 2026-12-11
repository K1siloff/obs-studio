//! Sous-titres CEA-608 dans la vidéo diffusée, comme libobs : le texte
//! (`obs_output_output_caption_text2`) attend dans une file, puis part avec
//! la première image dont l'horodatage atteint la fin du sous-titre
//! précédent (`send_interleaved`), dans un SEI ajouté au paquet
//! (`add_caption`).
//!
//! Le SEI est celui de `libcaption` (`deps/libcaption`) : le texte est
//! posé dans un écran de 15 lignes de 32 caractères
//! (`caption_frame_from_text`), puis chaque ligne devient des paires de
//! caractères EIA-608 dans des messages CEA-708 de 31 paires au plus
//! (`sei_from_caption_frame`), avec les octets d'échappement d'H.264
//! (`sei_render`). Les particularités de la bibliothèque sont reprises
//! telles quelles (parité calculée avant l'ajout de la colonne dans le
//! préambule, ligne arrêtée au premier caractère sans équivalent EIA-608,
//! seul le premier message porté en AV1) : le banc de parité compare au C
//! octet par octet.

use std::collections::VecDeque;

/// `SCREEN_ROWS`, `SCREEN_COLS`.
pub const ROWS: usize = 15;
pub const COLS: usize = 32;
/// `CAPTION_LINE_BYTES` : texte gardé par sous-titre.
pub const LINE_BYTES: usize = 4 * COLS;
/// Durée d'affichage d'`obs_output_output_caption_text1`.
pub const DEFAULT_DURATION: f64 = 2.0;

// `eia608_control_t`.
const RESUME_CAPTION_LOADING: u16 = 0x1420;
const ERASE_NON_DISPLAYED_MEMORY: u16 = 0x142E;
const END_OF_CAPTION: u16 = 0x142F;
const TAB_OFFSET_0: u16 = 0x1720;
/// `eia608_reverse_row_map`.
const REVERSE_ROW_MAP: [u16; 16] = [2, 3, 4, 5, 10, 11, 12, 13, 14, 15, 0, 6, 7, 8, 9, 1];
/// `sei_type_user_data_registered_itu_t_t35`.
const SEI_ITU_T_T35: u8 = 4;
/// `country_united_states`, `t35_provider_atsc`, `GA94`.
const COUNTRY_US: u8 = 181;
const PROVIDER_ATSC: u16 = 49;
const GA94: [u8; 4] = *b"GA94";
/// `OBS_OBU_METADATA`, `METADATA_TYPE_ITUT_T35`.
const OBU_METADATA: u8 = 5;
const METADATA_ITUT_T35: u8 = 4;

/// Octet à `i`, zéro au-delà (la chaîne C finit par des zéros).
fn at(s: &[u8], i: usize) -> u8 {
    s.get(i).copied().unwrap_or(0)
}

/// `eia608_parity_byte` : parité impaire sur le bit 7.
pub fn parity_byte(b: u8) -> u8 {
    let v = b & 0x7F;
    if v.count_ones().is_multiple_of(2) { v | 0x80 } else { v }
}

/// `eia608_parity`.
pub fn parity(w: u16) -> u16 {
    (u16::from(parity_byte((w >> 8) as u8)) << 8) | u16::from(parity_byte(w as u8))
}

fn is_basicna(cc: u16) -> bool {
    cc & 0x6000 != 0
}

fn is_specialna(cc: u16) -> bool {
    cc & 0x7770 == 0x1130
}

fn is_westeu(cc: u16) -> bool {
    cc & 0x7660 == 0x1220
}

/// `utf8_char_length`.
fn char_len(s: &[u8], i: usize) -> usize {
    const LEN: [usize; 32] =
        [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 2, 2, 2, 2, 3, 3, 4, 0];
    let c = at(s, i);
    if c == 0 { 0 } else { LEN[usize::from((c >> 3) & 0x1F)] }
}

/// `utf8_char_whitespace`.
fn whitespace(s: &[u8], i: usize) -> bool {
    let c = at(s, i);
    c <= b' ' || c == 0x7F || (c == 0xC2 && at(s, i + 1) == 0xA0)
}

/// `_utf8_newline`.
fn newline(s: &[u8], i: usize) -> bool {
    matches!(at(s, i), b'\r' | b'\n')
}

/// `utf8_wrap_length` : caractères à poser avant de passer à la ligne.
fn wrap_length(s: &[u8], mut i: usize, size: usize) -> usize {
    let mut split_at = size;
    for count in 0..=size {
        if newline(s, i) {
            return count;
        } else if whitespace(s, i) {
            split_at = count;
        }
        i += char_len(s, i);
    }
    split_at
}

/// `_eia608_from_utf8` (table de `eia608_from_utf8.re2c`) : code EIA-608
/// du caractère UTF-8 au début de `s`, 0 s'il n'en a pas.
pub fn from_utf8(s: &[u8]) -> u16 {
    let (a, b, c) = (at(s, 0), at(s, 1), at(s, 2));
    match a {
        0x27 => 0x1229,
        0x2A => 0x1228,
        0x5C => 0x132B,
        0x5E => 0x132C,
        0x5F => 0x132D,
        0x60 => 0x1226,
        0x7B => 0x1329,
        0x7C => 0x132E,
        0x7D => 0x132A,
        0x7E => 0x132F,
        0x20..=0x7E => u16::from(a) << 8,
        0xC2 => match b {
            0xA0 => 0x1139,
            0xA1 => 0x1227,
            0xA2 => 0x1135,
            0xA3 => 0x1136,
            0xA4 => 0x1336,
            0xA5 => 0x1335,
            0xA6 => 0x1337,
            0xA9 => 0x122B,
            0xAB => 0x123E,
            0xAE => 0x1130,
            0xB0 => 0x1131,
            0xBB => 0x123F,
            0xBD => 0x1132,
            0xBF => 0x1133,
            _ => 0,
        },
        0xC3 => match b {
            0x80 => 0x1230,
            0x81 => 0x1220,
            0x82 => 0x1231,
            0x83 => 0x1320,
            0x84 => 0x1330,
            0x85 => 0x1338,
            0x87 => 0x1232,
            0x88 => 0x1233,
            0x89 => 0x1221,
            0x8A => 0x1234,
            0x8B => 0x1235,
            0x8C => 0x1323,
            0x8D => 0x1322,
            0x8E => 0x1237,
            0x8F => 0x1238,
            0x91 => 0x7D00,
            0x92 => 0x1325,
            0x93 => 0x1222,
            0x94 => 0x123A,
            0x95 => 0x1327,
            0x96 => 0x1332,
            0x98 => 0x133A,
            0x99 => 0x123B,
            0x9A => 0x1223,
            0x9B => 0x123D,
            0x9C => 0x1224,
            0x9F => 0x1334,
            0xA0 => 0x1138,
            0xA1 => 0x2A00,
            0xA2 => 0x113B,
            0xA3 => 0x1321,
            0xA4 => 0x1331,
            0xA5 => 0x1339,
            0xA7 => 0x7B00,
            0xA8 => 0x113A,
            0xA9 => 0x5C00,
            0xAA => 0x113C,
            0xAB => 0x1236,
            0xAC => 0x1324,
            0xAD => 0x5E00,
            0xAE => 0x113D,
            0xAF => 0x1239,
            0xB1 => 0x7E00,
            0xB2 => 0x1326,
            0xB3 => 0x5F00,
            0xB4 => 0x113E,
            0xB5 => 0x1328,
            0xB6 => 0x1333,
            0xB7 => 0x7C00,
            0xB8 => 0x133B,
            0xB9 => 0x123C,
            0xBA => 0x6000,
            0xBB => 0x113F,
            0xBC => 0x1225,
            _ => 0,
        },
        0xE2 => match (b, c) {
            (0x80, 0x94) => 0x122A,
            (0x80, 0x98) => 0x1226,
            (0x80, 0x99) => 0x2700,
            (0x80, 0x9C) => 0x122E,
            (0x80, 0x9D) => 0x122F,
            (0x80, 0xA2) => 0x122D,
            (0x84, 0xA0) => 0x122C,
            (0x84, 0xA2) => 0x1134,
            (0x94, 0x8C) => 0x133C,
            (0x94, 0x90) => 0x133D,
            (0x94, 0x94) => 0x133E,
            (0x94, 0x98) => 0x133F,
            (0x96, 0x88) => 0x7F00,
            (0x99, 0xAA) => 0x1137,
            _ => 0,
        },
        _ => 0,
    }
}

/// `eia608_from_utf8_1` sur le canal 0.
fn from_utf8_1(s: &[u8]) -> u16 {
    match from_utf8(s) {
        0 => 0,
        cc => parity(cc),
    }
}

/// `eia608_from_basicna`.
fn from_basicna(a: u16, b: u16) -> u16 {
    if !is_basicna(a) || !is_basicna(b) {
        return 0;
    }
    parity((a & 0xFF00) | ((b & 0xFF00) >> 8))
}

/// `eia608_row_column_pramble` (canal 0, sans soulignement) : la parité
/// est calculée avant l'ajout de la colonne, comme dans la bibliothèque.
fn row_column_preamble(row: usize, col: usize) -> u16 {
    let row = REVERSE_ROW_MAP[row & 0x0F];
    let x = 0x10 | (col / 4) as u16;
    parity(0x1040 | ((row << 7) & 0x0700) | ((row << 5) & 0x0020)) | ((x << 1) & 0x001E)
}

/// Écran de sous-titres : chaque case garde un caractère UTF-8 (vide :
/// aucun).
pub struct Frame {
    cells: [[[u8; 5]; COLS]; ROWS],
}

impl Frame {
    fn cell(&self, r: usize, c: usize) -> &[u8] {
        let d = &self.cells[r][c];
        &d[..d.iter().position(|&b| b == 0).unwrap_or(5)]
    }

    /// Texte d'une ligne (essais).
    #[cfg(test)]
    pub fn row(&self, r: usize) -> String {
        let bytes: Vec<u8> = (0..COLS).flat_map(|c| self.cell(r, c).to_vec()).collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// `caption_frame_from_text` : `text` est la chaîne C, sans son zéro
    /// final.
    pub fn from_text(text: &[u8]) -> Self {
        let mut f = Self { cells: [[[0; 5]; COLS]; ROWS] };
        let mut size = text.len() as i64;
        let mut i = 0usize;
        let mut r = 0usize;
        while at(text, i) != 0 && size != 0 && r < ROWS {
            while size != 0 && whitespace(text, i) {
                let s = char_len(text, i);
                if s == 0 {
                    // Le C bouclerait sans fin (chaîne mal formée).
                    return f;
                }
                i += s;
                size -= s as i64;
            }
            let count = wrap_length(text, i, COLS);
            for c in 0..count {
                let len = char_len(text, i);
                f.write_char(r, c, text, i);
                i += len;
                size -= len as i64;
            }
            if count > 0 {
                r += 1;
            }
        }
        f
    }

    /// `caption_frame_write_char`.
    fn write_char(&mut self, r: usize, c: usize, s: &[u8], i: usize) {
        if from_utf8(&s[i.min(s.len())..]) == 0 || r >= ROWS || c >= COLS {
            return;
        }
        let len = char_len(s, i);
        if len == 0 {
            return;
        }
        let cell = &mut self.cells[r][c];
        *cell = [0; 5];
        for (k, b) in cell.iter_mut().take(len).enumerate() {
            *b = at(s, i + k);
        }
    }
}

/// Messages CEA-708 en construction (`sei_encode_eia608`).
struct Encoder {
    messages: Vec<Vec<u8>>,
    cc: Vec<u16>,
}

impl Encoder {
    /// `cea708_add_cc_data` (valide, champ 1).
    fn add(&mut self, cc: u16) {
        if self.cc.len() < 31 {
            self.cc.push(cc);
        }
    }

    /// `sei_append_708` : `cea708_render` puis un nouveau message.
    fn append(&mut self) {
        let mut m = vec![COUNTRY_US, (PROVIDER_ATSC >> 8) as u8, PROVIDER_ATSC as u8];
        m.extend_from_slice(&GA94);
        m.push(3);
        m.push(0x40 | (self.cc.len() as u8 & 0x1F));
        m.push(0xFF);
        for &cc in &self.cc {
            m.extend_from_slice(&[0xFC, (cc >> 8) as u8, cc as u8]);
        }
        m.push(0xFF);
        self.messages.push(m);
        self.cc.clear();
    }

    /// `sei_encode_eia608` ; 0 termine le sous-titre.
    fn encode(&mut self, cc: u16) {
        if self.cc.len() == 31 {
            self.append();
        }
        if self.cc.is_empty() {
            self.add(parity(RESUME_CAPTION_LOADING));
            self.add(parity(RESUME_CAPTION_LOADING));
        }
        if cc == 0 {
            self.encode(parity(END_OF_CAPTION));
            self.encode(parity(END_OF_CAPTION));
            self.append();
            return;
        }
        self.add(cc);
    }
}

/// `sei_from_caption_frame` : messages `user_data_registered_itu_t_t35`.
pub fn messages(f: &Frame) -> Vec<Vec<u8>> {
    let space = from_utf8_1(b" ");
    let mut e = Encoder { messages: Vec::new(), cc: Vec::new() };
    e.add(parity(ERASE_NON_DISPLAYED_MEMORY));
    e.add(parity(RESUME_CAPTION_LOADING));
    for r in 0..ROWS {
        let mut c = 0;
        while c < COLS && f.cell(r, c).is_empty() {
            c += 1;
        }
        if c == COLS {
            continue;
        }
        e.encode(row_column_preamble(r, c));
        let tab = (c % 4) as u16;
        if tab != 0 {
            e.encode(parity(TAB_OFFSET_0 | tab));
        }
        let mut prev = 0u16;
        while c < COLS && !f.cell(r, c).is_empty() {
            let cc = from_utf8_1(f.cell(r, c));
            if cc == 0 {
            } else if is_basicna(prev) {
                if is_basicna(cc) {
                    e.encode(from_basicna(prev, cc));
                } else if is_westeu(cc) {
                    e.encode(from_basicna(prev, space));
                    e.encode(cc);
                } else {
                    e.encode(prev);
                    e.encode(cc);
                }
                prev = 0;
            } else if is_westeu(cc) {
                e.encode(space);
                e.encode(cc);
            } else if is_basicna(cc) {
                prev = cc;
            } else {
                e.encode(cc);
            }
            if is_specialna(cc) {
                e.encode(parity(RESUME_CAPTION_LOADING));
            }
            c += 1;
        }
        if prev != 0 {
            e.encode(prev);
        }
    }
    e.encode(0);
    e.messages
}

/// `_copy_from_rbsp` : octets d'échappement (`00 00 03`).
pub(crate) fn escape(out: &mut Vec<u8>, mut p: &[u8]) {
    while !p.is_empty() {
        let size = p.len();
        let mut off = 2;
        let bytes = loop {
            if off >= size {
                break size;
            }
            if p[off] > 3 {
                off += 3;
            } else if p[off - 1] != 0 {
                off += 2;
            } else if p[off - 2] != 0 {
                off += 1;
            } else {
                break off;
            }
        };
        out.extend_from_slice(&p[..bytes]);
        if bytes == size {
            return;
        }
        out.push(3);
        p = &p[bytes..];
    }
}

/// `sei_render` : l'unité NAL SEI d'H.264 (type 6, sans code de début).
pub fn render(messages: &[Vec<u8>]) -> Vec<u8> {
    if messages.is_empty() {
        return Vec::new();
    }
    let mut out = vec![6u8];
    for m in messages {
        out.push(SEI_ITU_T_T35);
        let mut size = m.len();
        while size >= 255 {
            out.push(255);
            size -= 255;
        }
        out.push(size as u8);
        escape(&mut out, m);
    }
    out.push(0x80);
    out
}

/// SEI d'un texte (`caption_frame_from_text`, `sei_from_caption_frame`,
/// `sei_render`).
#[cfg(test)]
pub fn sei_from_text(text: &[u8]) -> Vec<u8> {
    render(&messages(&Frame::from_text(text)))
}

/// `encode_uleb128`.
pub(crate) fn uleb128(mut v: u64, out: &mut Vec<u8>) {
    loop {
        let b = (v & 0x7F) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

/// `metadata_obu` (`METADATA_TYPE_ITUT_T35`).
fn metadata_obu(payload: &[u8]) -> Vec<u8> {
    let mut out = vec![(OBU_METADATA << 3) | (1 << 1)];
    uleb128(1 + payload.len() as u64 + 1, &mut out);
    out.push(METADATA_ITUT_T35);
    out.extend_from_slice(payload);
    out.push(0x80);
    out
}

/// Codec de la vidéo diffusée (`encoder->info.codec`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    Avc,
    Hevc,
    Av1,
    Other,
}

impl Codec {
    /// D'après le nom d'encodeur d'avcodec.
    pub fn of(avcodec: &str) -> Self {
        if avcodec.contains("264") {
            Self::Avc
        } else if avcodec.contains("hevc") || avcodec.contains("265") {
            Self::Hevc
        } else if avcodec.contains("av1") {
            Self::Av1
        } else {
            Self::Other
        }
    }
}

/// `add_caption` pour un sous-titre texte : le paquet reçoit le SEI (H.264,
/// HEVC) ou l'OBU de métadonnées (AV1). `None` : le sous-titre reste en
/// file (image de priorité trop haute, code de début HEVC absent) ;
/// `Some(false)` : consommé sans être porté (autre codec).
pub fn add_caption(data: &mut Vec<u8>, text: &[u8], priority: u8, codec: Codec) -> Option<bool> {
    const NAL_START: [u8; 4] = [0, 0, 0, 1];
    if priority > 1 {
        return None;
    }
    let mut hevc_header = [0u8; 2];
    if codec == Codec::Hevc {
        let start = if data.starts_with(&NAL_START[1..]) {
            3
        } else if data.starts_with(&NAL_START) {
            4
        } else {
            return None;
        };
        hevc_header = [at(data, start), at(data, start + 1)];
    }
    let msgs = messages(&Frame::from_text(text));
    match codec {
        Codec::Avc => {
            data.extend_from_slice(&NAL_START);
            data.extend_from_slice(&render(&msgs));
        }
        Codec::Hevc => {
            let sei = render(&msgs);
            data.extend_from_slice(&NAL_START[1..]);
            // NAL 40 (SEI suffixe), même couche et même niveau temporel.
            data.push((40 << 1) | (hevc_header[0] & 0x01));
            data.push(hevc_header[1]);
            data.extend_from_slice(&sei[1..]);
        }
        Codec::Av1 => {
            if let Some(first) = msgs.first() {
                data.extend_from_slice(&metadata_obu(first));
            }
        }
        Codec::Other => return Some(false),
    }
    Some(true)
}

/// Sous-titres d'une piste vidéo.
#[derive(Default)]
struct Lane {
    queue: VecDeque<(Vec<u8>, f64)>,
    /// `caption_timestamp` : fin d'affichage du dernier sous-titre envoyé.
    next_at: f64,
}

/// File de sous-titres d'une sortie (`caption_track_data`), une par piste
/// vidéo.
pub struct Track {
    lanes: Vec<Lane>,
}

impl Default for Track {
    fn default() -> Self {
        Self::new(1)
    }
}

impl Track {
    pub fn new(videos: usize) -> Self {
        Self { lanes: (0..videos.max(1)).map(|_| Lane::default()).collect() }
    }

    /// `obs_output_output_caption_text2` : texte coupé à `LINE_BYTES`
    /// octets (`snprintf`).
    pub fn push(&mut self, text: &str, duration: f64) {
        let b = text.as_bytes();
        let end = b.iter().position(|&c| c == 0).unwrap_or(b.len()).min(LINE_BYTES);
        for l in &mut self.lanes {
            l.queue.push_back((b[..end].to_vec(), duration));
        }
    }

    /// `obs_output_actual_start` : nouvelle connexion.
    pub fn restart(&mut self) {
        for l in &mut self.lanes {
            l.next_at = 0.0;
        }
    }

    /// Sous-titres en attente.
    #[cfg(test)]
    pub fn pending(&self) -> usize {
        self.lanes[0].queue.len()
    }

    /// `send_interleaved` : image vidéo de la piste `lane` à `seconds` (son
    /// `pts` dans la base de l'encodeur).
    pub fn on_video(&mut self, lane: usize, data: &mut Vec<u8>, seconds: f64, priority: u8, codec: Codec) {
        let Some(l) = self.lanes.get_mut(lane) else { return };
        let Some((text, duration)) = l.queue.front() else {
            return;
        };
        if l.next_at > seconds {
            return;
        }
        let duration = *duration;
        match add_caption(data, text, priority, codec) {
            None => {}
            Some(carried) => {
                l.queue.pop_front();
                if carried {
                    l.next_at = seconds + duration;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texte_mis_en_ecran() {
        let f = Frame::from_text("  Bonjour à tous, voici un sous-titre assez long pour passer à la ligne".as_bytes());
        assert_eq!(f.row(0), "Bonjour à tous, voici un");
        assert_eq!(f.row(1), "sous-titre assez long pour");
        assert_eq!(f.row(2), "passer à la ligne");
        assert_eq!(f.row(3), "");
        // Retours à la ligne, lignes vides sautées.
        let f = Frame::from_text(b"un\r\n\r\ndeux");
        assert_eq!((f.row(0).as_str(), f.row(1).as_str()), ("un", "deux"));
    }

    #[test]
    fn sei_h264_echappe() {
        let sei = sei_from_text(b"A");
        assert_eq!(sei[0], 6);
        assert_eq!(*sei.last().expect("fin"), 0x80);
        // Aucune suite 00 00 0x (x ≤ 3) dans la charge utile.
        assert!(!sei.windows(3).any(|w| w[0] == 0 && w[1] == 0 && w[2] <= 3));
        let mut out = Vec::new();
        escape(&mut out, &[0, 0, 1, 5, 0, 0, 0, 0]);
        assert_eq!(out, [0, 0, 3, 1, 5, 0, 0, 3, 0, 0]);
    }

    #[test]
    fn file_et_priorites() {
        let mut t = Track::default();
        t.push("salut", 2.0);
        t.push("encore", 2.0);
        let mut p = vec![0, 0, 0, 1, 0x65];
        // Image de référence : rien.
        t.on_video(0, &mut p, 0.0, 2, Codec::Avc);
        assert_eq!((p.len(), t.pending()), (5, 2));
        t.on_video(0, &mut p, 0.0, 0, Codec::Avc);
        assert_eq!(&p[5..10], &[0, 0, 0, 1, 6]);
        assert_eq!(t.pending(), 1);
        // Le suivant attend la fin du premier.
        let mut q = vec![0, 0, 0, 1, 0x41];
        t.on_video(0, &mut q, 1.9, 0, Codec::Avc);
        assert_eq!(q.len(), 5);
        t.on_video(0, &mut q, 2.0, 0, Codec::Avc);
        assert!(q.len() > 5);
        // HEVC : en-tête de NAL repris, type 40.
        let mut h = vec![0, 0, 0, 1, 0x02, 0x01, 0xAA];
        assert_eq!(add_caption(&mut h, b"x", 0, Codec::Hevc), Some(true));
        assert_eq!(&h[7..12], &[0, 0, 1, 80, 0x01]);
        // AV1 : OBU de métadonnées.
        let mut a = vec![0x12, 0];
        assert_eq!(add_caption(&mut a, b"x", 0, Codec::Av1), Some(true));
        assert_eq!(a[2], 0x2A);
        assert_eq!(*a.last().expect("fin"), 0x80);
        // Autre codec : consommé sans rien ajouter.
        let mut v = vec![1, 2];
        assert_eq!(add_caption(&mut v, b"x", 0, Codec::Other), Some(false));
        assert_eq!(v, [1, 2]);
    }
}
