//! Signal-processing building blocks for the EchLub engine: decibels, constant-power pan, a glide that
//! settles exactly, peak, cubic resampling, a radix-2 FFT. Everything that runs per block
//! takes buffers the caller owns and never allocates; whatever allocates
//! (resampling a file on import) says so and is meant for a worker thread.
//! Synthesis is not here: this crate holds only what every sound source shares.
//!
//! Platform-neutral: no I/O, no clock, no threads; builds for
//! `wasm32-unknown-unknown`. [`math`] holds the transcendental functions
//! every DAW crate uses (portable: the same bits on every target and
//! build profile).

pub mod fft;
pub mod math;
pub mod pan;
pub mod tilt;

pub use pan::PanLaw;

/// Decibels to a linear gain; at or below -120 dB it is silence.
pub fn db_to_gain(db: f32) -> f32 {
    if db <= -120.0 {
        0.0
    } else {
        math::pow10(db / 20.0)
    }
}

/// Constant-power pan law: `pan` -1 (left) .. 1 (right) to (left, right)
/// gains, each 1/sqrt(2) (-3 dB) in the centre.
pub fn pan_gains(pan: f32) -> (f32, f32) {
    let a = (pan.clamp(-1.0, 1.0) + 1.0) * std::f32::consts::FRAC_PI_4;
    (math::cos(a), math::sin(a))
}

/// A parameter that glides to its target (one-pole), so gain and pan
/// changes do not click. About 99% of the way in `ms`.
#[derive(Debug, Clone, Copy)]
pub struct Smoothed {
    target: f32,
    /// Distance still to go (value = target + diff). Kept apart so it
    /// decays to exactly zero: `target + (value - target) * coef` stalls a
    /// few float steps short of the target.
    diff: f32,
    coef: f32,
}

impl Smoothed {
    pub fn new(value: f32, sample_rate: u32, ms: f32) -> Self {
        let n = (ms / 1000.0 * sample_rate as f32).max(1.0);
        Self {
            target: value,
            diff: 0.0,
            coef: math::exp(-4.6 / n),
        }
    }
    pub fn set(&mut self, target: f32) {
        self.diff += self.target - target;
        self.target = target;
    }
    /// Jump to the target at once (a new graph, a seek while stopped).
    pub fn snap(&mut self) {
        self.diff = 0.0;
    }
    pub fn target(&self) -> f32 {
        self.target
    }
    /// Where it is now.
    pub fn value(&self) -> f32 {
        self.target + self.diff
    }
    /// Be at `value` now, gliding on to the same target (automation hands
    /// a level back to the fader).
    pub fn jump_to(&mut self, value: f32) {
        self.diff = value - self.target;
    }
    #[inline]
    pub fn tick(&mut self) -> f32 {
        self.diff *= self.coef;
        if self.diff.abs() < 1e-7 {
            self.diff = 0.0;
        }
        self.target + self.diff
    }
    pub fn settled(&self) -> bool {
        self.diff == 0.0
    }
    /// A settled glide over a block of `frames` (at least 1): the one value
    /// each of `frames` calls of [`Smoothed::tick`] would return, leaving
    /// the state as they would (`None` if it is not settled, or `frames`
    /// is 0: use `tick`). A settled `tick` returns exactly `target` (made
    /// `+0.0` if it was `-0.0`: the sum with the zero `diff`) and leaves
    /// `diff` at `+0.0`; this does the same once, so a loop over the block
    /// may use the value as a constant (and vectorise) with the same bits.
    #[inline]
    pub fn hold(&mut self, frames: usize) -> Option<f32> {
        if frames == 0 || self.diff != 0.0 {
            return None;
        }
        // What the first tick does to a zero `diff` of either sign.
        self.diff = 0.0;
        Some(self.target + self.diff)
    }
}

/// Peak of a block, for meters.
pub fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0f32, |m, v| m.max(v.abs()))
}

/// The number of frames [`resample`] makes of `n` frames at `from` Hz
/// brought to `to` Hz (and `n` when the rates are equal).
pub fn resampled_len(n: u64, from: u32, to: u32) -> u64 {
    if from == to {
        n
    } else {
        n * to as u64 / from as u64
    }
}

/// Output frame `k` of the resampler: the cubic Hermite through the four
/// source frames around `k * step`, read through `at` (which clamps at the
/// file's ends). The one definition [`resample`] and [`resample_range`]
/// share, so a page of output equals the same frames of the whole.
#[inline]
fn resample_at(k: u64, step: f64, at: impl Fn(isize) -> f32) -> f32 {
    let t = k as f64 * step;
    let i = t.floor() as isize;
    let f = (t - i as f64) as f32;
    let (y0, y1, y2, y3) = (at(i - 1), at(i), at(i + 1), at(i + 2));
    let c1 = 0.5 * (y2 - y0);
    let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
    ((c3 * f + c2) * f + c1) * f + y1
}

/// Resample `x` from `from` Hz to `to` Hz (cubic Hermite). Allocates: for
/// importing files off the audio thread, not for live use.
pub fn resample(x: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || x.is_empty() {
        return x.to_vec();
    }
    let n = ((x.len() as u64 * to as u64) / from as u64) as usize;
    let step = from as f64 / to as f64;
    let at = |i: isize| x[i.clamp(0, x.len() as isize - 1) as usize];
    (0..n as u64).map(|k| resample_at(k, step, at)).collect()
}

/// The source frames `[first, end)` that output frames `k0..k1` of
/// [`resample`] read from a file of `total` frames: output `k` reads
/// `floor(k * step) - 1 ..= floor(k * step) + 2`, clamped to the file (a
/// two-frame halo either side of the page, taken from the neighbouring
/// data; the clamp is the file's, not the page's). Equal rates read the
/// frames themselves. Empty when there is nothing to read.
pub fn resample_source_range(total: u64, from: u32, to: u32, k0: u64, k1: u64) -> std::ops::Range<u64> {
    if total == 0 || k1 <= k0 {
        return 0..0;
    }
    if from == to {
        return k0.min(total)..k1.min(total);
    }
    let step = from as f64 / to as f64;
    let lo = ((k0 as f64 * step).floor() as i64 - 1).max(0) as u64;
    let hi = ((((k1 - 1) as f64 * step).floor() as i64 + 2).max(0) as u64).min(total - 1);
    lo.min(total - 1)..hi + 1
}

/// Output frames `k0 .. k0 + out.len()` of `resample(whole, from, to)`,
/// made from `x`: the source frames `x0 .. x0 + x.len()` of a file that is
/// `total` frames long (at least [`resample_source_range`] of the page).
/// Bit-identical to the same frames of the whole, because it is the same
/// function of the global `k` and the file's ends. `out` must lie inside
/// [`resampled_len`].
pub fn resample_range(x: &[f32], x0: u64, total: u64, from: u32, to: u32, k0: u64, out: &mut [f32]) {
    if from == to {
        for (j, o) in out.iter_mut().enumerate() {
            *o = x[(k0 + j as u64 - x0) as usize];
        }
        return;
    }
    let step = from as f64 / to as f64;
    let last = total as isize - 1;
    let at = |i: isize| x[(i.clamp(0, last) as u64 - x0) as usize];
    for (j, o) in out.iter_mut().enumerate() {
        *o = resample_at(k0 + j as u64, step, at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pan_is_constant_power() {
        for p in [-1.0, -0.5, 0.0, 0.3, 1.0] {
            let (l, r) = pan_gains(p);
            assert!((l * l + r * r - 1.0).abs() < 1e-6);
        }
        let (l, r) = pan_gains(-1.0);
        assert!((l - 1.0).abs() < 1e-6 && r.abs() < 1e-6);
    }

    #[test]
    fn smoothing_reaches_its_target_without_a_jump() {
        let mut s = Smoothed::new(0.0, 48_000, 10.0);
        s.set(1.0);
        let first = s.tick();
        assert!(first > 0.0 && first < 0.01, "{first}");
        for _ in 0..4800 {
            s.tick();
        }
        assert!(s.settled());
    }

    /// `hold` is `frames` ticks of a settled glide, bit for bit: the value
    /// of every tick, the state left behind, and what a later `set` or
    /// `jump_to` makes of it; for targets of every kind (signed zeros,
    /// denormals, infinities, NaN) and a `diff` of either zero.
    #[test]
    fn hold_is_what_ticks_of_a_settled_glide_return() {
        let targets = [0.0f32, -0.0, 1.0, -1.0, 0.5, 1e-40, -1e-40, f32::MIN_POSITIVE, 1e30, f32::INFINITY, f32::NEG_INFINITY, f32::NAN, 0.123_456_78];
        for &target in &targets {
            for diff in [0.0f32, -0.0] {
                for frames in [1usize, 2, 17, 128] {
                    let mut a = Smoothed::new(target, 48_000, 10.0);
                    a.diff = diff;
                    let mut b = a;
                    let v = a.hold(frames).expect("settled");
                    for _ in 0..frames {
                        assert_eq!(b.tick().to_bits(), v.to_bits(), "target {target:?} diff {diff:?}");
                    }
                    assert_eq!(a.diff.to_bits(), b.diff.to_bits());
                    assert_eq!(a.value().to_bits(), b.value().to_bits());
                    assert!(a.settled() && b.settled());
                    for next in [0.7f32, -0.0, 0.0, target] {
                        let (mut x, mut y) = (a, b);
                        x.set(next);
                        y.set(next);
                        assert_eq!((x.diff.to_bits(), x.target.to_bits()), (y.diff.to_bits(), y.target.to_bits()));
                        x.jump_to(0.25);
                        y.jump_to(0.25);
                        assert_eq!(x.diff.to_bits(), y.diff.to_bits());
                    }
                }
            }
        }
    }

    #[test]
    fn hold_declines_a_glide_in_motion_and_an_empty_block() {
        let mut s = Smoothed::new(0.0, 48_000, 10.0);
        assert!(s.hold(0).is_none());
        s.set(1.0);
        assert!(s.hold(64).is_none());
        // Gliding on: its ticks are untouched by the refused hold.
        let mut t = s;
        assert_eq!(s.tick().to_bits(), t.tick().to_bits());
        for _ in 0..48_000 {
            s.tick();
        }
        assert_eq!(s.hold(1), Some(1.0));
    }

    #[test]
    fn resampling_keeps_a_sine_and_its_length() {
        let x: Vec<f32> = (0..44_100).map(|i| math::sin(i as f32 * 440.0 * std::f32::consts::TAU / 44_100.0)).collect();
        let y = resample(&x, 44_100, 48_000);
        assert_eq!(y.len(), 48_000);
        let worst = (100..47_900)
            .map(|i| (y[i] - math::sin(i as f32 * 440.0 * std::f32::consts::TAU / 48_000.0)).abs())
            .fold(0.0f32, f32::max);
        assert!(worst < 1e-3, "{worst}");
    }

    /// A page of the resampler, made from only its source window (halo
    /// included), is the same bits as those frames of the whole, for every
    /// page size and rate pair, at the file's ends too.
    #[test]
    fn resample_range_equals_the_same_frames_of_the_whole() {
        let mut seed = 0x1234_5678_9abc_def0u64;
        let mut noise = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 40) as f32 / 8_388_608.0) - 1.0
        };
        for total in [1usize, 2, 3, 5, 100, 1_001, 20_000] {
            let x: Vec<f32> = (0..total).map(|_| noise()).collect();
            for (from, to) in [(44_100u32, 48_000u32), (48_000, 44_100), (48_000, 48_000), (22_050, 48_000), (96_000, 48_000), (8_000, 48_000)] {
                let whole = resample(&x, from, to);
                assert_eq!(whole.len() as u64, resampled_len(total as u64, from, to));
                for page in [1usize, 2, 7, 127, 1_000, 32_768] {
                    let mut k0 = 0usize;
                    while k0 < whole.len() {
                        let k1 = (k0 + page).min(whole.len());
                        let r = resample_source_range(total as u64, from, to, k0 as u64, k1 as u64);
                        assert!(r.end <= total as u64 && r.start <= r.end);
                        let mut out = vec![0.0f32; k1 - k0];
                        resample_range(&x[r.start as usize..r.end as usize], r.start, total as u64, from, to, k0 as u64, &mut out);
                        for (j, v) in out.iter().enumerate() {
                            assert_eq!(v.to_bits(), whole[k0 + j].to_bits(), "total {total} {from}->{to} page {page} frame {}", k0 + j);
                        }
                        k0 = k1;
                    }
                }
            }
        }
    }
}

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;
