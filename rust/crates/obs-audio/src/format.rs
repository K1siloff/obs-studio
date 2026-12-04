//! Formats audio (`media-io/audio-io.h`), calculs de temps
//! (`util/util_uint64.h`) et décibels (`media-io/audio-math.h`).

/// Échantillons par tic du fil audio (`AUDIO_OUTPUT_FRAMES`).
pub const AUDIO_OUTPUT_FRAMES: usize = 1024;
/// Pistes de mixage (`MAX_AUDIO_MIXES`).
pub const MAX_AUDIO_MIXES: usize = 6;
/// Canaux audio au plus (`MAX_AUDIO_CHANNELS`).
pub const MAX_AUDIO_CHANNELS: usize = 8;
/// Canaux de sortie d'une vue (`MAX_CHANNELS`) : 0 à 5 pour les scènes et
/// les transitions, les suivants pour les périphériques audio globaux.
pub const MAX_CHANNELS: usize = 64;

/// `enum audio_format`
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum AudioFormat {
    #[default]
    Unknown,
    U8,
    S16,
    S32,
    Float,
    U8Planar,
    S16Planar,
    S32Planar,
    FloatPlanar,
}

impl AudioFormat {
    /// `get_audio_bytes_per_channel`
    pub fn bytes_per_channel(self) -> usize {
        match self {
            AudioFormat::U8 | AudioFormat::U8Planar => 1,
            AudioFormat::S16 | AudioFormat::S16Planar => 2,
            AudioFormat::Float | AudioFormat::FloatPlanar | AudioFormat::S32 | AudioFormat::S32Planar => 4,
            AudioFormat::Unknown => 0,
        }
    }

    /// `is_audio_planar`
    pub fn is_planar(self) -> bool {
        matches!(
            self,
            AudioFormat::U8Planar | AudioFormat::S16Planar | AudioFormat::S32Planar | AudioFormat::FloatPlanar
        )
    }
}

/// `enum speaker_layout`
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum SpeakerLayout {
    #[default]
    Unknown,
    Mono,
    Stereo,
    TwoPointOne,
    FourPointZero,
    FourPointOne,
    FivePointOne,
    SevenPointOne,
}

impl SpeakerLayout {
    /// Valeur de l'énumération C (`SPEAKERS_7POINT1` vaut 8).
    pub fn to_int(self) -> i32 {
        match self {
            SpeakerLayout::Unknown => 0,
            SpeakerLayout::Mono => 1,
            SpeakerLayout::Stereo => 2,
            SpeakerLayout::TwoPointOne => 3,
            SpeakerLayout::FourPointZero => 4,
            SpeakerLayout::FourPointOne => 5,
            SpeakerLayout::FivePointOne => 6,
            SpeakerLayout::SevenPointOne => 8,
        }
    }

    pub fn from_int(v: i32) -> Self {
        match v {
            1 => SpeakerLayout::Mono,
            2 => SpeakerLayout::Stereo,
            3 => SpeakerLayout::TwoPointOne,
            4 => SpeakerLayout::FourPointZero,
            5 => SpeakerLayout::FourPointOne,
            6 => SpeakerLayout::FivePointOne,
            8 => SpeakerLayout::SevenPointOne,
            _ => SpeakerLayout::Unknown,
        }
    }

    /// `get_audio_channels`
    pub fn channels(self) -> usize {
        match self {
            SpeakerLayout::Unknown => 0,
            SpeakerLayout::Mono => 1,
            SpeakerLayout::Stereo => 2,
            SpeakerLayout::TwoPointOne => 3,
            SpeakerLayout::FourPointZero => 4,
            SpeakerLayout::FourPointOne => 5,
            SpeakerLayout::FivePointOne => 6,
            SpeakerLayout::SevenPointOne => 8,
        }
    }
}

/// `get_audio_planes`
pub fn audio_planes(format: AudioFormat, speakers: SpeakerLayout) -> usize {
    if format.is_planar() { speakers.channels() } else { 1 }
}

/// `get_audio_size` : octets pour `frames` échantillons.
pub fn audio_size(format: AudioFormat, speakers: SpeakerLayout, frames: u32) -> usize {
    let planar = format.is_planar();
    (if planar { 1 } else { speakers.channels() }) * format.bytes_per_channel() * frames as usize
}

/// `util_mul_div64` : `num * mul / div` sans débordement intermédiaire.
#[inline]
pub fn mul_div64(num: u64, mul: u64, div: u64) -> u64 {
    ((num as u128 * mul as u128) / div as u128) as u64
}

/// `audio_frames_to_ns`
#[inline]
pub fn audio_frames_to_ns(sample_rate: usize, frames: u64) -> u64 {
    mul_div64(frames, 1_000_000_000, sample_rate as u64)
}

/// `ns_to_audio_frames`
#[inline]
pub fn ns_to_audio_frames(sample_rate: usize, ns: u64) -> u64 {
    mul_div64(ns, sample_rate as u64, 1_000_000_000)
}

/// `mul_to_db`
pub fn mul_to_db(mul: f32) -> f32 {
    if mul == 0.0 { f32::NEG_INFINITY } else { 20.0 * mul.log10() }
}

/// `db_to_mul`
pub fn db_to_mul(db: f32) -> f32 {
    if db.is_finite() { 10.0f32.powf(db / 20.0) } else { 0.0 }
}
