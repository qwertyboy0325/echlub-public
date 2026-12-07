//! The spectrum of one stretch of signal, scaled two ways at once: as the
//! peak amplitude of a sine (a sine of amplitude `A` reads `A` at its
//! peak) and as power per bin (summing the bins of a band gives the band's
//! power, a sine of amplitude `A` giving `A^2 / 2`, white noise of variance
//! `s^2` giving `s^2` over the whole spectrum).
//!
//! Amplitude is for reading tones; power is for noise and bands
//! ([`crate::bands`]). The window and the zero padding are the caller's
//! choice ([`Settings`]).

use echlub_dsp::fft::Fft;

use crate::window::{self, Window};

/// Longest FFT this module will run (2^22 points, 32 MiB per buffer).
pub const MAX_FFT: usize = 1 << 22;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    pub window: Window,
    /// The FFT is at least this many times the frame (rounded up to a
    /// power of two): interpolates between bins, adds no resolution.
    pub zero_pad: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            window: Window::Hann,
            zero_pad: 4,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Spectrum {
    /// Sine peak amplitude per bin, `0..=fft/2` (DC and Nyquist included).
    pub amplitude: Vec<f64>,
    /// Power per bin (one-sided): sums to the signal's mean square.
    pub power: Vec<f64>,
    /// Spacing of the bins, Hz (after zero padding).
    pub bin_hz: f64,
    /// Frequency resolution of the frame itself: sample rate / frame
    /// length, Hz (the bin spacing before zero padding).
    pub frame_bin_hz: f64,
    /// Equivalent noise bandwidth of one bin, Hz.
    pub enbw_hz: f64,
    pub window: Window,
    pub sample_rate: u32,
}

impl Spectrum {
    /// The spectrum of all of `x` (at most [`MAX_FFT`] samples are used).
    /// `None` under 8 samples.
    pub fn of(x: &[f32], sample_rate: u32, s: &Settings) -> Option<Spectrum> {
        if x.len() < 8 || sample_rate == 0 {
            return None;
        }
        let used = x.len().min(MAX_FFT);
        let n = (used.next_power_of_two() * s.zero_pad.max(1).next_power_of_two()).min(MAX_FFT);
        let w = s.window.coefficients(used);
        let s1: f64 = w.iter().sum();
        let s2: f64 = w.iter().map(|v| v * v).sum();
        let mut re = vec![0.0; n];
        let mut im = vec![0.0; n];
        for i in 0..used {
            re[i] = x[i] as f64 * w[i];
        }
        Fft::new(n).run(&mut re, &mut im, false);
        let half = n / 2;
        let mut amplitude = Vec::with_capacity(half + 1);
        let mut power = Vec::with_capacity(half + 1);
        for k in 0..=half {
            let m2 = re[k] * re[k] + im[k] * im[k];
            let edge = k == 0 || k == half;
            amplitude.push(m2.sqrt() * if edge { 1.0 } else { 2.0 } / s1);
            // Parseval over the padded FFT: sum_k |X_k|^2 = n sum (x w)^2.
            power.push(m2 * if edge { 1.0 } else { 2.0 } / (n as f64 * s2));
        }
        let frame_bin_hz = sample_rate as f64 / used as f64;
        Some(Spectrum {
            amplitude,
            power,
            bin_hz: sample_rate as f64 / n as f64,
            frame_bin_hz,
            enbw_hz: window::enbw_bins(&w) * frame_bin_hz,
            window: s.window,
            sample_rate,
        })
    }

    /// Frequency of bin `k`, Hz.
    pub fn freq(&self, k: f64) -> f64 {
        k * self.bin_hz
    }

    /// Amplitude in dB, full-scale sine = 0 (floored at -300 dB).
    pub fn db(&self) -> Vec<f64> {
        self.amplitude.iter().map(|&a| amp_db(a)).collect()
    }

    /// Mean square of everything between `lo_hz` and `hi_hz` (bins whose
    /// centre falls in `lo_hz..hi_hz`).
    pub fn band_power(&self, lo_hz: f64, hi_hz: f64) -> f64 {
        let (a, b) = self.bin_range(lo_hz, hi_hz);
        self.power[a..b].iter().sum()
    }

    /// Bins whose centre falls in `lo_hz..hi_hz`.
    pub fn bin_range(&self, lo_hz: f64, hi_hz: f64) -> (usize, usize) {
        let last = self.power.len();
        let a = ((lo_hz / self.bin_hz).ceil().max(0.0) as usize).min(last);
        let b = ((hi_hz / self.bin_hz).ceil().max(0.0) as usize).clamp(a, last);
        (a, b)
    }

    /// `points` values covering `0..max_hz`, each the loudest bin's
    /// amplitude in dB over the span it covers (for drawing: peaks survive).
    pub fn reduced_db(&self, max_hz: f64, points: usize) -> Vec<f64> {
        let last = ((max_hz / self.bin_hz) as usize).clamp(1, self.amplitude.len());
        let points = points.clamp(1, last);
        (0..points)
            .map(|i| {
                let a = i * last / points;
                let b = ((i + 1) * last / points).max(a + 1).min(last);
                amp_db(self.amplitude[a..b].iter().copied().fold(0.0, f64::max))
            })
            .collect()
    }
}

/// Linear amplitude to dB (full scale = 0), floored at -300 dB.
pub fn amp_db(a: f64) -> f64 {
    20.0 * a.max(1e-15).log10()
}

/// Power (mean square) to dB with a full-scale sine (power 1/2) at 0 dB,
/// floored at -300 dB.
pub fn power_db(p: f64) -> f64 {
    10.0 * (2.0 * p).max(1e-30).log10()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testsignal::white_noise;

    fn sine(sr: u32, n: usize, f: f64, a: f64) -> Vec<f32> {
        (0..n)
            .map(|i| (a * (std::f64::consts::TAU * f * i as f64 / sr as f64).sin()) as f32)
            .collect()
    }

    #[test]
    fn flat_top_reads_a_sines_amplitude_between_bins() {
        let sr = 48_000;
        let n = 8192;
        let frame_bin = sr as f64 / n as f64;
        for offset in [0.0, 0.25, 0.5] {
            let f = (100.0 + offset) * frame_bin;
            let s = Spectrum::of(
                &sine(sr, n, f, 0.5),
                sr,
                &Settings {
                    window: Window::FlatTop,
                    zero_pad: 1,
                },
            )
            .unwrap();
            let peak = s.amplitude.iter().copied().fold(0.0, f64::max);
            assert!(
                (amp_db(peak) - amp_db(0.5)).abs() < 0.02,
                "offset {offset}: {peak}"
            );
        }
    }

    #[test]
    fn hann_with_padding_reads_within_a_tenth_of_a_db() {
        let sr = 44_100;
        let x = sine(sr, 10_000, 1234.5, 0.25);
        let s = Spectrum::of(&x, sr, &Settings::default()).unwrap();
        let (k, peak) =
            s.amplitude
                .iter()
                .enumerate()
                .fold((0, 0.0), |b, (k, &a)| if a > b.1 { (k, a) } else { b });
        assert!(
            (amp_db(peak) - amp_db(0.25)).abs() < 0.1,
            "{}",
            amp_db(peak)
        );
        assert!((s.freq(k as f64) - 1234.5).abs() <= s.bin_hz);
    }

    #[test]
    fn power_sums_to_the_mean_square() {
        let sr = 48_000;
        let x = white_noise(sr, 0.5, 0.5, 7);
        let ms: f64 = x.iter().map(|&v| (v as f64) * (v as f64)).sum::<f64>() / x.len() as f64;
        for w in Window::ALL {
            let s = Spectrum::of(
                &x,
                sr,
                &Settings {
                    window: w,
                    zero_pad: 2,
                },
            )
            .unwrap();
            let total: f64 = s.power.iter().sum();
            // Windowing weights the middle of the frame: equal on average.
            assert!((total / ms - 1.0).abs() < 0.05, "{w:?}: {total} vs {ms}");
        }
        let tone = sine(sr, 48_000, 1000.0, 1.0);
        let s = Spectrum::of(&tone, sr, &Settings::default()).unwrap();
        assert!((power_db(s.band_power(900.0, 1100.0))).abs() < 0.01);
    }

    #[test]
    fn too_short_is_none() {
        assert!(Spectrum::of(&[0.0; 4], 48_000, &Settings::default()).is_none());
    }
}
