//! Analysis of recorded sound, on plain sample buffers.
//!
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
//! `wasm32-unknown-unknown`. The `pluck` example reads a WAV file and
//! reports each hit's pitch, partials and, given the string's length and
//! mass, its tension.
//!
//! Every threshold in [`pitch`] and [`hits`] was set on voices and on
//! synthesised mouth and hand sounds; for another source they are
//! starting points, not calibrated values.

#![forbid(unsafe_code)]

pub mod filter;
pub mod hits;
pub mod onset;
pub mod partials;
pub mod pitch;
pub mod pluck;
pub mod stats;
pub mod string;
pub mod testsignal;
pub mod units;
