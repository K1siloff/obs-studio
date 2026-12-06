//! Moteur audio d'OBS en Rust.
//!
//! - [`format`] : formats, haut-parleurs, temps et décibels ;
//! - [`source`] : l'audio d'une source (tampons, horodatage, volume, actions
//!   datées, balance, mono) ;
//! - [`engine`] : le tic de mixage (`obs-audio.c`) et les sorties
//!   (`media-io/audio-io.c`) ;
//! - [`controls`] : faders et vumètres (`obs-audio-controls.c`) ;
//! - [`filters`] : filtres audio d'`obs-filters` ;
//! - [`rnnoise`] : RNNoise, pour la suppression du bruit.
//!
//! Le comportement est comparé au C de libobs, compilé à côté, par les
//! tests de parité d'`obs-bench`.

pub mod controls;
pub mod engine;
pub mod filters;
pub mod format;
pub mod rnnoise;
pub mod source;
mod speex;

pub use controls::{Fader, FaderType, Levels, PeakMeterType, Volmeter, WsMeter};
pub use engine::{
    Audio, AudioInfo, AudioSource, AudioThread, BufferingState, Clock, ManualClock, OutputFn, SystemClock,
};
pub use format::{
    AUDIO_OUTPUT_FRAMES, AudioFormat, MAX_AUDIO_CHANNELS, MAX_AUDIO_MIXES, MAX_CHANNELS, SpeakerLayout, db_to_mul,
    mul_to_db,
};
pub use source::{DebugState, MonitoringType, SourceAudio};

#[cfg(test)]
mod tests;
