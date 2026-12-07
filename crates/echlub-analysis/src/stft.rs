//! Short-time spectra: a spectrogram, frame by frame.
//!
//! Frame `i` covers samples `i * hop .. i * hop + frame` (zeros past the
//! end), so its centre is at `(i * hop + frame / 2) / sample_rate`
//! seconds. Values are sine-amplitude dB as in [`crate::spectrum`] (a
//! steady full-scale sine reads 0 dB at its peak bin, give or take the
//! window's scalloping between bins).

use echlub_dsp::fft::Fft;

use crate::spectrum::{amp_db, MAX_FFT};
use crate::window::Window;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// Frame length, samples.
    pub frame: usize,
    /// Step between frames, samples.
    pub hop: usize,
    pub window: Window,
    /// FFT length: the frame rounded up to a power of two, times this.
    pub zero_pad: usize,
}

impl Default for Settings {
    /// 2048-sample Hann frames, a quarter frame apart (43 ms and 11 ms at
    /// 48 kHz).
    fn default() -> Self {
        Settings {
            frame: 2048,
            hop: 512,
            window: Window::Hann,
            zero_pad: 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Spectrogram {
    /// `frames[i][k]`: frame `i`, bin `k` (`0..=fft/2`), dB.
    pub frames: Vec<Vec<f32>>,
    pub bin_hz: f64,
    /// Seconds between frames.
    pub hop_s: f64,
    /// Seconds from the signal start to the centre of frame 0.
    pub first_centre_s: f64,
}

impl Spectrogram {
    /// Centre of frame `i`, seconds.
    pub fn time_s(&self, i: usize) -> f64 {
        self.first_centre_s + i as f64 * self.hop_s
    }
}

/// The spectrogram of `x`. At least one frame when `x` is not empty.
pub fn spectrogram(x: &[f32], sample_rate: u32, s: &Settings) -> Spectrogram {
    let frame = s.frame.clamp(8, MAX_FFT);
    let hop = s.hop.max(1);
    let n = (frame.next_power_of_two() * s.zero_pad.max(1).next_power_of_two()).min(MAX_FFT);
    let w = s.window.coefficients(frame);
    let gain = 2.0 / w.iter().sum::<f64>();
    let fft = Fft::new(n);
    let mut re = vec![0.0; n];
    let mut im = vec![0.0; n];
    let mut frames = Vec::new();
    let mut start = 0;
    while !x.is_empty() {
        re.iter_mut().for_each(|v| *v = 0.0);
        im.iter_mut().for_each(|v| *v = 0.0);
        for (i, wi) in w.iter().enumerate() {
            if let Some(&v) = x.get(start + i) {
                re[i] = v as f64 * wi;
            }
        }
        fft.run(&mut re, &mut im, false);
        frames.push(
            (0..=n / 2)
                .map(|k| {
                    let edge = k == 0 || k == n / 2;
                    let a = (re[k] * re[k] + im[k] * im[k]).sqrt()
                        * gain
                        * if edge { 0.5 } else { 1.0 };
                    amp_db(a) as f32
                })
                .collect(),
        );
        if start + frame >= x.len() {
            break;
        }
        start += hop;
    }
    Spectrogram {
        frames,
        bin_hz: sample_rate as f64 / n as f64,
        hop_s: hop as f64 / sample_rate as f64,
        first_centre_s: frame as f64 / 2.0 / sample_rate as f64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sine_that_changes_pitch_shows_in_the_right_frames() {
        let sr = 48_000;
        // 0.5 s at 1 kHz, then 0.5 s at 3 kHz, amplitude 0.5.
        let x: Vec<f32> = (0..sr as usize)
            .map(|i| {
                let f = if i < sr as usize / 2 { 1000.0 } else { 3000.0 };
                (0.5 * (std::f64::consts::TAU * f * i as f64 / sr as f64).sin()) as f32
            })
            .collect();
        let g = spectrogram(&x, sr, &Settings::default());
        // Last frame starts at the last hop whose frame still reaches the end.
        assert_eq!(g.frames.len(), (x.len() - 2048).div_ceil(512) + 1);
        let loudest = |i: usize| {
            let f = &g.frames[i];
            let k = (0..f.len()).max_by(|&a, &b| f[a].total_cmp(&f[b])).unwrap();
            (k as f64 * g.bin_hz, f[k])
        };
        let early = (0..g.frames.len()).find(|&i| g.time_s(i) > 0.1).unwrap();
        let late = (0..g.frames.len()).find(|&i| g.time_s(i) > 0.8).unwrap();
        let (f1, l1) = loudest(early);
        let (f2, _) = loudest(late);
        assert!((f1 - 1000.0).abs() <= g.bin_hz && (f2 - 3000.0).abs() <= g.bin_hz);
        // -6 dB for amplitude 0.5, within Hann's 1.42 dB scalloping.
        assert!((l1 as f64 + 6.02).abs() < 1.5, "{l1}");
    }

    #[test]
    fn short_and_empty_input() {
        assert!(spectrogram(&[], 48_000, &Settings::default())
            .frames
            .is_empty());
        assert_eq!(
            spectrogram(&[0.1; 100], 48_000, &Settings::default())
                .frames
                .len(),
            1
        );
    }
}
