//! Analysis of recorded sound, on plain sample buffers.
//!
//! Spectra and levels:
//! - [`window`]: analysis windows, their coherent gain, noise bandwidth
//!   and leakage.
//! - [`spectrum`]: the spectrum of a stretch, as sine amplitude and as
//!   power per bin.
//! - [`peaks`]: the tones that stand out of a spectrum, between bins.
//! - [`bands`]: octave and fractional-octave band levels (IEC 61260
//!   centres).
//! - [`stft`]: short-time spectra (spectrograms).
//! - [`loudness`]: ITU-R BS.1770-4 / EBU R128 loudness (momentary,
//!   short-term, integrated, loudness range), sample peak and true peak.
//! - [`stereo`]: phase correlation, mid/side levels and width, balance
//!   and goniometer points, overall and over time.
//! - [`modal`]: a ringing sound as decaying sines, each mode's frequency,
//!   decay rate (T60, Q), amplitude and phase, beyond the FFT's
//!   resolution (matrix pencil).
//!
//! Time and pitch:
//! - [`pitch`]: monophonic pitch tracking (YIN) with level gating.
//! - [`hits`]: hits in a recording (sudden level rises over the noise
//!   floor), each with band energy shares, centroid, zero-crossing rate,
//!   decay time and number of bursts.
//! - [`onset`]: onsets of a stereo source and the length of each hit's low
//!   body (the time-stretcher's transient finder).
//! - [`partials`]: the frequencies and levels of a ringing tone's partials
//!   and the stiffness (inharmonicity) that bends them sharp.
//! - [`pluck`]: a take of plucked strings, hit by hit (the three above in
//!   order), for the `pluck` example and the browser page.
//! - [`string`]: the tension of a string from its fundamental, length and
//!   mass per length.
//! - [`filter`], [`stats`], [`units`], [`testsignal`]: small helpers the
//!   others share.
//!
//! Platform-neutral: no I/O, no clock, no threads; builds for
//! `wasm32-unknown-unknown`. The command-line tool `echlub-analyze`
//! (crate `echlub-analysis-cli`) runs all of it on audio files.
//!
//! Every threshold in [`pitch`] and [`hits`] was set on voices and on
//! synthesised mouth and hand sounds; for another source they are
//! starting points, not calibrated values.

#![forbid(unsafe_code)]

pub mod bands;
pub mod filter;
pub mod hits;
mod linalg;
pub mod loudness;
pub mod modal;
pub mod onset;
pub mod partials;
pub mod peaks;
pub mod pitch;
pub mod pluck;
pub mod spectrum;
pub mod stats;
pub mod stereo;
pub mod stft;
pub mod string;
pub mod testsignal;
pub mod units;
pub mod window;
