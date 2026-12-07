//! Deterministic synthetic signals for tests and the calibration demo.
//! They stand in for a voice only loosely; they are not evidence about
//! real voices.

use std::f64::consts::TAU;

/// Harmonic tone with `harmonics` partials at 1/k amplitude; `f0_at(t)`
/// gives the instantaneous fundamental, so glides and vibrato are exact.
pub fn harmonic_tone(
    sample_rate: u32,
    seconds: f64,
    f0_at: impl Fn(f64) -> f64,
    amplitude: f64,
    harmonics: usize,
) -> Vec<f32> {
    let n = (seconds * sample_rate as f64).round() as usize;
    let norm: f64 = (1..=harmonics).map(|k| 1.0 / k as f64).sum();
    let mut phase = 0.0f64;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let t = i as f64 / sample_rate as f64;
        phase = (phase + TAU * f0_at(t) / sample_rate as f64) % TAU;
        let s: f64 = (1..=harmonics)
            .map(|k| (phase * k as f64).sin() / k as f64)
            .sum();
        out.push((amplitude * s / norm) as f32);
    }
    out
}

/// Uniform white noise in `-amplitude..amplitude` from a fixed-seed LCG.
pub fn white_noise(sample_rate: u32, seconds: f64, amplitude: f64, seed: u64) -> Vec<f32> {
    let n = (seconds * sample_rate as f64).round() as usize;
    let mut state = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
    (0..n)
        .map(|_| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let u = (state >> 11) as f64 / (1u64 << 53) as f64;
            (amplitude * (2.0 * u - 1.0)) as f32
        })
        .collect()
}

/// Multiply by an attack/decay envelope (linear attack, exponential decay).
pub fn envelope(signal: &mut [f32], sample_rate: u32, attack_s: f64, decay_tau_s: f64) {
    let attack = (attack_s * sample_rate as f64).max(1.0);
    for (i, s) in signal.iter_mut().enumerate() {
        let t = i as f64;
        let gain = if t < attack {
            t / attack
        } else {
            (-(t - attack) / (decay_tau_s * sample_rate as f64)).exp()
        };
        *s *= gain as f32;
    }
}

/// Add `clip` into `buffer` starting at `at_s` (truncated at the end).
pub fn mix_at(buffer: &mut [f32], sample_rate: u32, at_s: f64, clip: &[f32]) {
    let start = (at_s * sample_rate as f64).round() as usize;
    for (dst, src) in buffer.iter_mut().skip(start).zip(clip) {
        *dst += *src;
    }
}
