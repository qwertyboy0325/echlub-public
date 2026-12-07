//! Analysis windows and the two numbers that say how a window scales a
//! spectrum: its coherent gain (how much of a sine's amplitude survives)
//! and its equivalent noise bandwidth (how many bins of noise one bin
//! collects).
//!
//! Which window: [`Window::Hann`] is the general default; [`Window::FlatTop`]
//! reads a sine's amplitude to within about 0.01 dB wherever it falls
//! between bins, at the cost of a wide peak; [`Window::BlackmanHarris`]
//! keeps leakage under -92 dB, for a soft partial next to a loud one;
//! [`Window::Rectangular`] only for signals that repeat exactly in the
//! frame.
//!
//! All windows are periodic ("DFT-even"): `w[i]` for `i/n` over one full
//! period, so overlapping Hann frames at half a frame apart add to a
//! constant.

use echlub_dsp::math;

const TAU: f64 = std::f64::consts::TAU;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Window {
    Rectangular,
    Hann,
    Hamming,
    /// 4-term Blackman-Harris (Harris 1978), sidelobes -92 dB.
    BlackmanHarris,
    /// 5-term flat-top (as in MATLAB's `flattopwin`), scalloping loss
    /// under 0.01 dB.
    FlatTop,
}

impl Window {
    /// Every window, in the order the names below list them.
    pub const ALL: [Window; 5] = [
        Window::Rectangular,
        Window::Hann,
        Window::Hamming,
        Window::BlackmanHarris,
        Window::FlatTop,
    ];

    /// The cosine-sum coefficients `a0 - a1 cos + a2 cos 2x - ...`.
    fn terms(self) -> &'static [f64] {
        match self {
            Window::Rectangular => &[1.0],
            Window::Hann => &[0.5, 0.5],
            Window::Hamming => &[0.54, 0.46],
            Window::BlackmanHarris => &[0.35875, 0.48829, 0.14128, 0.01168],
            Window::FlatTop => &[
                0.215_578_95,
                0.416_631_58,
                0.277_263_158,
                0.083_578_947,
                0.006_947_368,
            ],
        }
    }

    /// `n` periodic window values.
    pub fn coefficients(self, n: usize) -> Vec<f64> {
        let terms = self.terms();
        (0..n)
            .map(|i| {
                let x = TAU * i as f64 / n as f64;
                terms
                    .iter()
                    .enumerate()
                    .map(|(k, a)| {
                        let sign = if k % 2 == 0 { 1.0 } else { -1.0 };
                        sign * a * if k == 0 { 1.0 } else { math::cos(k as f64 * x) }
                    })
                    .sum()
            })
            .collect()
    }

    /// How loud this window's leakage can be `d` frame bins from a tone,
    /// in dB relative to the tone: 0 inside the main lobe, then the
    /// envelope of the sidelobes (highest sidelobe, falling at the
    /// window's rate). A peak under a louder one's mask may be its
    /// sidelobe; [`crate::peaks`] drops those.
    pub fn leakage_db(self, d: f64) -> f64 {
        // (highest sidelobe dB, where it starts in bins, fall dB/decade)
        let (level, first, fall) = match self {
            Window::Rectangular => (-13.26, 1.43, 20.0),
            Window::Hann => (-31.47, 2.36, 60.0),
            Window::Hamming => (-42.68, 2.0, 20.0),
            Window::BlackmanHarris => (-92.0, 4.0, 20.0),
            Window::FlatTop => (-93.0, 5.0, 20.0),
        };
        let d = d.abs();
        if d < 0.8 * first {
            0.0
        } else {
            level - fall * (d.max(first) / first).log10()
        }
    }

    /// The name the command line and file formats use.
    pub fn name(self) -> &'static str {
        match self {
            Window::Rectangular => "rect",
            Window::Hann => "hann",
            Window::Hamming => "hamming",
            Window::BlackmanHarris => "blackman-harris",
            Window::FlatTop => "flat-top",
        }
    }

    /// The window [`Window::name`] gives, case-insensitive.
    pub fn parse(name: &str) -> Option<Window> {
        let n = name.to_ascii_lowercase();
        Window::ALL.into_iter().find(|w| w.name() == n)
    }
}

/// Mean of the window: a sine of amplitude `A` peaks at `A * gain * n / 2`
/// in an `n`-point FFT bin it falls on exactly.
pub fn coherent_gain(w: &[f64]) -> f64 {
    if w.is_empty() {
        return 0.0;
    }
    w.iter().sum::<f64>() / w.len() as f64
}

/// Equivalent noise bandwidth in bins of the unpadded frame:
/// `n * sum(w^2) / sum(w)^2` (1 for the rectangle, 1.5 for Hann).
pub fn enbw_bins(w: &[f64]) -> f64 {
    let s1: f64 = w.iter().sum();
    let s2: f64 = w.iter().map(|v| v * v).sum();
    if s1 == 0.0 {
        return 0.0;
    }
    w.len() as f64 * s2 / (s1 * s1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gains_and_bandwidths_match_the_textbook_values() {
        // Harris 1978, table 1 (periodic windows, large n).
        let n = 4096;
        for (w, gain, enbw) in [
            (Window::Rectangular, 1.0, 1.0),
            (Window::Hann, 0.5, 1.5),
            (Window::Hamming, 0.54, 1.3628),
            (Window::BlackmanHarris, 0.35875, 2.0044),
            (Window::FlatTop, 0.215_578_95, 3.7702),
        ] {
            let c = w.coefficients(n);
            assert!((coherent_gain(&c) - gain).abs() < 1e-9, "{w:?} gain");
            assert!(
                (enbw_bins(&c) - enbw).abs() < 1e-3,
                "{w:?} enbw {}",
                enbw_bins(&c)
            );
        }
    }

    #[test]
    fn hann_frames_half_a_frame_apart_add_to_a_constant() {
        let n = 64;
        let w = Window::Hann.coefficients(n);
        for i in 0..n / 2 {
            assert!((w[i] + w[i + n / 2] - 1.0).abs() < 1e-12);
        }
    }

    #[test]
    fn names_round_trip() {
        for w in Window::ALL {
            assert_eq!(Window::parse(w.name()), Some(w));
        }
        assert_eq!(Window::parse("Flat-Top"), Some(Window::FlatTop));
        assert_eq!(Window::parse("kaiser"), None);
    }
}
