//! Monophonic pitch estimation (YIN, de Cheveigné & Kawahara 2002).
//!
//! [`Yin::estimate`] does not allocate, so the same estimator can later run
//! inside an audio callback. Its analysis span is
//! [`YinConfig::frame_len`] samples (~38 ms at 48 kHz with the voice
//! defaults): fine for calibration and offline rendering, too long for the
//! real-time path, which needs a lower minimum pitch bound or a different
//! estimator.

use crate::units::rms_db;

/// A dip at twice the chosen lag this much deeper (relative) is the real
/// period. Clean periodic tones dip about equally at both lags.
const OCTAVE_CHECK_RATIO: f32 = 0.15;
/// Only a shallow first dip is checked (the onset case was 0.12; a clean
/// period dips near 0 at every multiple).
const OCTAVE_CHECK_FLOOR: f32 = 0.05;
/// See `YinConfig::subharmonic_check`: how much shallower than the chosen
/// dip the dip at a shorter period may be.
const SUBHARMONIC_MARGIN: f32 = 0.12;
/// ...checked only when the chosen dip is this shallow (a noisy frame; a
/// clean period dips near 0).
const SUBHARMONIC_FLOOR: f32 = 0.08;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct YinConfig {
    pub sample_rate: u32,
    /// Integration window in samples.
    pub window: usize,
    pub min_f0_hz: f32,
    pub max_f0_hz: f32,
    /// Cumulative-mean-normalised difference threshold (YIN paper: 0.10–0.15).
    pub threshold: f32,
    /// Check the chosen period's half and third: a dip there under this
    /// (and not much shallower than the chosen one) is the real period.
    /// In a quiet, noisy frame the dips at the real period stay just over
    /// `threshold` and the first one under it can be at twice or three
    /// times the period (read an octave or a twelfth low). 0 = off.
    pub subharmonic_check: f32,
}

impl YinConfig {
    /// Defaults for humming and singing: 60–1000 Hz, ~21 ms window.
    pub fn voice(sample_rate: u32) -> Self {
        Self {
            sample_rate,
            window: (sample_rate as usize * 1024) / 48_000,
            min_f0_hz: 60.0,
            max_f0_hz: 1000.0,
            threshold: 0.15,
            subharmonic_check: 0.0,
        }
    }

    pub fn tau_min(&self) -> usize {
        ((self.sample_rate as f32 / self.max_f0_hz).floor() as usize).max(2)
    }

    pub fn tau_max(&self) -> usize {
        (self.sample_rate as f32 / self.min_f0_hz).ceil() as usize
    }

    /// Samples one estimate looks at.
    pub fn frame_len(&self) -> usize {
        self.window + self.tau_max() + 1
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PitchEstimate {
    pub f0_hz: f32,
    /// Normalised difference at the chosen lag: 0 = perfectly periodic.
    pub aperiodicity: f32,
}

/// YIN estimator with a preallocated difference buffer.
#[derive(Debug, Clone)]
pub struct Yin {
    config: YinConfig,
    diff: Vec<f32>,
}

impl Yin {
    pub fn new(config: YinConfig) -> Self {
        Self {
            diff: vec![0.0; config.tau_max() + 2],
            config,
        }
    }

    pub fn config(&self) -> &YinConfig {
        &self.config
    }

    /// Estimate the pitch of the first [`YinConfig::frame_len`] samples of
    /// `frame`. `None` when the frame is too short or not periodic enough.
    pub fn estimate(&mut self, frame: &[f32]) -> Option<PitchEstimate> {
        let w = self.config.window;
        let tau_max = self.config.tau_max();
        if frame.len() < self.config.frame_len() {
            return None;
        }

        // Difference function, then cumulative mean normalisation in place.
        self.diff[0] = 1.0;
        let mut running = 0.0f32;
        for tau in 1..=tau_max {
            let d: f32 = frame[..w]
                .iter()
                .zip(&frame[tau..tau + w])
                .map(|(a, b)| (a - b) * (a - b))
                .sum();
            running += d;
            self.diff[tau] = if running > 0.0 {
                d * tau as f32 / running
            } else {
                1.0
            };
        }

        // First dip below threshold, followed down to its local minimum.
        let mut tau = self.config.tau_min();
        let mut chosen = None;
        while tau < tau_max {
            if self.diff[tau] < self.config.threshold {
                while tau + 1 < tau_max && self.diff[tau + 1] < self.diff[tau] {
                    tau += 1;
                }
                chosen = Some(tau);
                break;
            }
            tau += 1;
        }
        let mut tau = chosen?;
        // An onset with a strong 2nd harmonic dips below the threshold at
        // half the period first, but only just; a much deeper dip at twice
        // the lag is the real period.
        if self.diff[tau] > OCTAVE_CHECK_FLOOR && 2 * tau + 2 < tau_max {
            let deep = (2 * tau - 2..=2 * tau + 2)
                .min_by(|&a, &b| self.diff[a].total_cmp(&self.diff[b]))
                .unwrap_or(2 * tau);
            if self.diff[deep] < OCTAVE_CHECK_RATIO * self.diff[tau] {
                tau = deep;
            }
        }

        if self.config.subharmonic_check > 0.0 && self.diff[tau] > SUBHARMONIC_FLOOR {
            for k in [3, 2] {
                let t = tau / k;
                if t < self.config.tau_min() + 2 {
                    continue;
                }
                let cand = (t - 2..=t + 2)
                    .min_by(|&a, &b| self.diff[a].total_cmp(&self.diff[b]))
                    .unwrap_or(t);
                if self.diff[cand] < self.config.subharmonic_check
                    && self.diff[cand] < self.diff[tau] + SUBHARMONIC_MARGIN
                {
                    tau = cand;
                    break;
                }
            }
        }

        // Parabolic interpolation for sub-sample period.
        let (a, b, c) = (self.diff[tau - 1], self.diff[tau], self.diff[tau + 1]);
        let denom = a - 2.0 * b + c;
        let shift = if denom.abs() > 1e-12 {
            (0.5 * (a - c) / denom).clamp(-1.0, 1.0)
        } else {
            0.0
        };
        Some(PitchEstimate {
            f0_hz: self.config.sample_rate as f32 / (tau as f32 + shift),
            aperiodicity: b,
        })
    }
}

/// One analysis frame of a tracked signal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    /// Centre of the integration window, seconds from the signal start.
    pub time_s: f64,
    pub rms_db: f64,
    /// `None` when below the level gate or not periodic.
    pub pitch: Option<PitchEstimate>,
}

/// Track pitch and level over a whole signal every `hop` samples. Frames
/// whose level is below `gate_db` are not pitch-analysed.
pub fn track(samples: &[f32], config: YinConfig, hop: usize, gate_db: f64) -> Vec<Frame> {
    let mut yin = Yin::new(config);
    let len = config.frame_len();
    let hop = hop.max(1);
    let mut frames = Vec::new();
    let mut start = 0;
    while start + len <= samples.len() {
        let frame = &samples[start..start + len];
        let level = rms_db(&frame[..config.window]);
        let pitch = if level >= gate_db {
            yin.estimate(frame)
        } else {
            None
        };
        frames.push(Frame {
            time_s: (start + config.window / 2) as f64 / config.sample_rate as f64,
            rms_db: level,
            pitch,
        });
        start += hop;
    }
    frames
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testsignal::{harmonic_tone, white_noise};
    use crate::units::cents;

    const SR: u32 = 48_000;

    #[test]
    fn finds_steady_pitches_within_five_cents() {
        let cfg = YinConfig::voice(SR);
        let mut yin = Yin::new(cfg);
        for f0 in [82.4, 110.0, 220.0, 440.0, 880.0] {
            let tone = harmonic_tone(SR, 0.1, |_| f0, 0.5, 6);
            let est = yin.estimate(&tone).expect("voiced");
            let err = cents(est.f0_hz as f64, f0);
            assert!(err.abs() < 5.0, "{f0} Hz -> {} ({err:.1} cents)", est.f0_hz);
            assert!(est.aperiodicity < 0.05);
        }
    }

    #[test]
    fn a_strong_second_harmonic_is_not_read_an_octave_up() {
        // A hum onset (from a real take): the 2nd harmonic 13 dB over the
        // fundamental, odd harmonics weak, a little breath noise. The
        // half-period dip passes the threshold first; the period's dip is
        // far deeper.
        let f0 = 196.0;
        let amps = [0.05, 0.22, 0.012, 0.08, 0.006, 0.03];
        let noise = white_noise(SR, 0.1, 0.004, 3);
        let tone: Vec<f32> = (0..noise.len())
            .map(|i| {
                let t = i as f64 / SR as f64;
                let h: f64 = amps
                    .iter()
                    .enumerate()
                    .map(|(k, a)| a * (std::f64::consts::TAU * f0 * (k + 1) as f64 * t).sin())
                    .sum();
                h as f32 + noise[i]
            })
            .collect();
        let est = Yin::new(YinConfig::voice(SR))
            .estimate(&tone)
            .expect("voiced");
        let err = cents(est.f0_hz as f64, f0);
        assert!(err.abs() < 20.0, "{} Hz ({err:.0} cents)", est.f0_hz);
    }

    #[test]
    fn rejects_silence_noise_and_short_frames() {
        let cfg = YinConfig::voice(SR);
        let mut yin = Yin::new(cfg);
        assert_eq!(yin.estimate(&vec![0.0; cfg.frame_len()]), None);
        assert_eq!(yin.estimate(&white_noise(SR, 0.1, 0.3, 7)), None);
        assert_eq!(yin.estimate(&[0.1; 100]), None);
    }

    #[test]
    fn track_gates_quiet_frames() {
        let cfg = YinConfig::voice(SR);
        let mut signal = vec![0.0f32; SR as usize / 2];
        signal.extend(harmonic_tone(SR, 0.5, |_| 220.0, 0.3, 4));
        let frames = track(&signal, cfg, 480, -50.0);
        let first = frames.first().unwrap();
        let last = frames.last().unwrap();
        assert!(first.pitch.is_none());
        assert!((last.pitch.unwrap().f0_hz - 220.0).abs() < 1.0);
        assert!(frames.windows(2).all(|w| w[1].time_s > w[0].time_s));
    }
}
