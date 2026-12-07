//! A take of plucked strings, hit by hit: find each pluck ([`crate::hits`]),
//! read its pitch over the ring ([`crate::pitch`]) and its partials
//! ([`crate::partials`]). Tension is left to [`crate::string`], so that the
//! length and mass can change without analysing again.

use crate::hits;
use crate::partials::{self, Report, Spectrum};
use crate::pitch::{track, YinConfig};
use crate::stats::median;

/// How a take is cut and read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// Skip this much after each onset (the pick or finger, not the ring).
    pub skip_s: f64,
    /// Analyse at most this much of each ring (to the next pluck at most).
    pub max_s: f64,
    /// The pitch tracker's range.
    pub min_f0_hz: f32,
    pub max_f0_hz: f32,
    pub partials: partials::Settings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            skip_s: 0.020,
            max_s: 1.0,
            min_f0_hz: 50.0,
            max_f0_hz: 4000.0,
            partials: partials::Settings::default(),
        }
    }
}

/// One pluck.
#[derive(Debug, Clone, PartialEq)]
pub struct Pluck {
    /// Where the pluck starts, seconds from the start of the take.
    pub onset_s: f64,
    /// The span analysed, seconds.
    pub from_s: f64,
    pub to_s: f64,
    /// `false` when no hit was detected and the analysis started where the
    /// sound first reaches half its peak instead.
    pub detected: bool,
    /// Median YIN pitch over the span and the number of pitched frames.
    pub pitch_hz: Option<f64>,
    pub pitched_frames: usize,
    /// The partials; `None` when there was no pitch or no clear peak.
    pub partials: Option<Report>,
    /// The span's spectrum (for drawing).
    pub spectrum: Option<Spectrum>,
}

/// Every pluck in `x` (mono).
pub fn analyse_take(x: &[f32], sample_rate: u32, s: &Settings) -> Vec<Pluck> {
    if sample_rate == 0 || x.is_empty() {
        return Vec::new();
    }
    let sr = sample_rate as f64;
    let found = hits::detect(x, sample_rate);
    let (starts, detected): (Vec<usize>, bool) = if found.is_empty() {
        // No hit (a file cut right at the pluck, or a sound that holds its
        // level, which the detector leaves out as a held note): start where
        // the sound first reaches half its peak.
        let hop = ((sr / 1000.0) as usize).max(1);
        let top = peak(x);
        let first = x
            .chunks(hop)
            .position(|c| peak(c) >= 0.5 * top)
            .map_or(0, |i| i * hop);
        (vec![first], false)
    } else {
        (
            found.iter().map(|h| (h.time_s * sr) as usize).collect(),
            true,
        )
    };

    let mut yin = YinConfig::voice(sample_rate);
    yin.min_f0_hz = s.min_f0_hz;
    yin.max_f0_hz = s.max_f0_hz;
    starts
        .iter()
        .enumerate()
        .map(|(i, &start)| {
            let from = (start + (s.skip_s * sr) as usize).min(x.len());
            let end = starts
                .get(i + 1)
                .copied()
                .unwrap_or(x.len())
                .min(start + (s.max_s * sr) as usize)
                .min(x.len())
                .max(from);
            let seg = &x[from..end];
            let pitches: Vec<f64> = track(seg, yin, (yin.window / 2).max(1), -60.0)
                .iter()
                .filter_map(|f| f.pitch.map(|p| p.f0_hz as f64))
                .collect();
            let pitch_hz = median(&pitches);
            let spectrum = Spectrum::of(seg, sample_rate);
            let partials = match (&spectrum, pitch_hz) {
                (Some(spec), Some(guess)) => {
                    partials::analyse_spectrum(spec, sample_rate, guess, &s.partials)
                }
                _ => None,
            };
            Pluck {
                onset_s: start as f64 / sr,
                from_s: from as f64 / sr,
                to_s: end as f64 / sr,
                detected,
                pitch_hz,
                pitched_frames: pitches.len(),
                partials,
                spectrum,
            }
        })
        .collect()
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, v| m.max(v.abs()))
}
