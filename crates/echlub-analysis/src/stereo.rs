//! Stereo image of a pair of channels: phase correlation, mid/side levels
//! and width, left/right balance, and goniometer (vectorscope) points.
//!
//! Definitions, since several are in use:
//!
//! - **Correlation** is the zero-lag correlation coefficient without
//!   mean removal, `sum(l r) / sqrt(sum(l l) sum(r r))`, the number of a
//!   phase-correlation meter: +1 for identical channels (mono), -1 for
//!   opposite polarity, near 0 for unrelated signals. `None` when a
//!   channel is silent (the ratio does not exist).
//! - **Mid and side** are `m = (l + r) / 2` and `s = (l - r) / 2`, so a
//!   mono signal has the same level in `m` as in each channel and none in
//!   `s`. Levels are RMS in dBFS (a full-scale sine reads -3.01 dB).
//! - **Width** is the side-to-mid ratio in dB, `20 log10(rms s / rms m)`:
//!   `-inf` for mono, 0 dB for unrelated channels of equal level, `+inf`
//!   for opposite polarity; `NaN` when both are silent.
//! - **Balance** compares the channels' RMS levels: `(r - l) / (r + l)`
//!   from -1 (only left) to +1 (only right), 0 for equal levels or two
//!   silent channels; `balance_db` is `20 log10(rms r / rms l)`.
//! - **Goniometer points** are `x = (l - r) / 2` (side) and
//!   `y = (l + r) / 2` (mid), so full-scale input stays inside the unit
//!   square: mono lies on the vertical axis, left only on the diagonal
//!   towards the upper left... precisely, left only at `(0.5, 0.5)`,
//!   right only at `(-0.5, 0.5)`, opposite polarity on the horizontal
//!   axis. Drawing `x` to the right and `y` up gives the usual
//!   vectorscope. Decimate with a step or a point budget.
//!
//! Windowed series are meter readings: the value at time `t` covers the
//! window that ends at `t`; only complete windows are reported. Each
//! window is computed from its samples (cost proportional to the signal
//! length times window over hop). All sums are in `f64`; the channels are
//! cut to the shorter one's length.

/// Levels and ratios of a stretch of stereo.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stats {
    /// Frames measured.
    pub frames: usize,
    /// `None` when either channel is silent.
    pub correlation: Option<f64>,
    /// RMS levels, dBFS (`-inf` for silence).
    pub left_db: f64,
    pub right_db: f64,
    pub mid_db: f64,
    pub side_db: f64,
    /// Side minus mid, dB.
    pub width_db: f64,
    /// -1 (left) to +1 (right).
    pub balance: f64,
    /// Right minus left, dB.
    pub balance_db: f64,
}

fn rms_db(sum_sq: f64, n: usize) -> f64 {
    if sum_sq > 0.0 && n > 0 {
        10.0 * (sum_sq / n as f64).log10()
    } else {
        f64::NEG_INFINITY
    }
}

/// Stats of the first `min(l.len(), r.len())` frames; `None` when empty.
pub fn stats(l: &[f32], r: &[f32]) -> Option<Stats> {
    let n = l.len().min(r.len());
    if n == 0 {
        return None;
    }
    let (mut ll, mut rr, mut lr, mut mm, mut ss) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for (&a, &b) in l.iter().zip(r) {
        let (a, b) = (a as f64, b as f64);
        ll += a * a;
        rr += b * b;
        lr += a * b;
        let (m, s) = ((a + b) / 2.0, (a - b) / 2.0);
        mm += m * m;
        ss += s * s;
    }
    let correlation = (ll > 0.0 && rr > 0.0).then(|| (lr / (ll * rr).sqrt()).clamp(-1.0, 1.0));
    let (rl, rrms) = ((ll / n as f64).sqrt(), (rr / n as f64).sqrt());
    let balance = if rl + rrms > 0.0 {
        (rrms - rl) / (rrms + rl)
    } else {
        0.0
    };
    Some(Stats {
        frames: n,
        correlation,
        left_db: rms_db(ll, n),
        right_db: rms_db(rr, n),
        mid_db: rms_db(mm, n),
        side_db: rms_db(ss, n),
        width_db: if mm == 0.0 && ss == 0.0 {
            f64::NAN
        } else {
            10.0 * (ss / mm).log10()
        },
        balance,
        balance_db: 20.0 * (rrms / rl).log10(),
    })
}

/// Phase correlation of the whole stretch; `None` when a channel is
/// silent or the stretch is empty.
pub fn correlation(l: &[f32], r: &[f32]) -> Option<f64> {
    stats(l, r)?.correlation
}

/// One window of a [`series`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    /// End of the window, seconds.
    pub time_s: f64,
    pub stats: Stats,
}

/// Stats of windows of `window_s` seconds every `hop_s` seconds (both at
/// least one sample; only complete windows). Empty when the signal is
/// shorter than one window.
pub fn series(l: &[f32], r: &[f32], rate: u32, window_s: f64, hop_s: f64) -> Vec<Frame> {
    let n = l.len().min(r.len());
    let window = ((window_s * rate as f64).round() as usize).max(1);
    let hop = ((hop_s * rate as f64).round() as usize).max(1);
    let mut out = Vec::new();
    let mut start = 0;
    while start + window <= n {
        let end = start + window;
        if let Some(stats) = stats(&l[start..end], &r[start..end]) {
            out.push(Frame {
                time_s: end as f64 / rate as f64,
                stats,
            });
        }
        start += hop;
    }
    out
}

/// A goniometer point: `x` side, `y` mid, both in `-1..=1` for samples in
/// that range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

/// The point of one frame.
pub fn point(l: f32, r: f32) -> Point {
    Point {
        x: (l - r) / 2.0,
        y: (l + r) / 2.0,
    }
}

/// Every `step`th frame (0 is read as 1) as a goniometer point.
pub fn goniometer(l: &[f32], r: &[f32], step: usize) -> Vec<Point> {
    l.iter()
        .zip(r)
        .step_by(step.max(1))
        .map(|(&a, &b)| point(a, b))
        .collect()
}

/// At most `max_points` points, evenly decimated (0 keeps every frame).
pub fn goniometer_at_most(l: &[f32], r: &[f32], max_points: usize) -> Vec<Point> {
    let n = l.len().min(r.len());
    let step = if max_points == 0 {
        1
    } else {
        n.div_ceil(max_points)
    };
    goniometer(l, r, step)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testsignal::white_noise;
    use std::f64::consts::TAU;

    fn tone(hz: f64, amp: f64, secs: f64, rate: u32, phase: f64) -> Vec<f32> {
        (0..(secs * rate as f64) as usize)
            .map(|i| (amp * (TAU * hz * i as f64 / rate as f64 + phase).sin()) as f32)
            .collect()
    }

    fn near(got: f64, want: f64, tol: f64, what: &str) {
        assert!((got - want).abs() <= tol, "{what}: {got} (want {want})");
    }

    #[test]
    fn identical_channels_correlate_fully_and_opposite_ones_negatively() {
        let x = white_noise(48_000, 1.0, 0.5, 1);
        let neg: Vec<f32> = x.iter().map(|v| -v).collect();
        near(correlation(&x, &x).unwrap(), 1.0, 1e-12, "L = R");
        near(correlation(&x, &neg).unwrap(), -1.0, 1e-12, "L = -R");
        // A quarter cycle apart: uncorrelated.
        let a = tone(440.0, 0.5, 1.0, 48_000, 0.0);
        let b = tone(440.0, 0.5, 1.0, 48_000, TAU / 4.0);
        near(correlation(&a, &b).unwrap(), 0.0, 1e-3, "90 degrees");
    }

    #[test]
    fn independent_noise_is_uncorrelated() {
        let a = white_noise(48_000, 2.0, 0.5, 1);
        let b = white_noise(48_000, 2.0, 0.5, 2);
        let r = correlation(&a, &b).unwrap();
        assert!(r.abs() < 0.05, "{r}");
        // Equal levels, unrelated: no preference for mid or side.
        let s = stats(&a, &b).unwrap();
        near(s.width_db, 0.0, 0.2, "width of independent noise");
        near(s.left_db, s.right_db, 0.2, "levels");
    }

    #[test]
    fn mid_and_side_levels_and_width() {
        let x = tone(1000.0, 1.0, 1.0, 48_000, 0.0);
        let silent = vec![0.0f32; x.len()];
        // Mono: all in the mid, at the channel's level; width -inf.
        let m = stats(&x, &x).unwrap();
        near(m.mid_db, -3.0103, 1e-3, "mid of a full-scale mono sine");
        assert_eq!(m.side_db, f64::NEG_INFINITY);
        assert_eq!(m.width_db, f64::NEG_INFINITY);
        // Opposite polarity: all in the side.
        let neg: Vec<f32> = x.iter().map(|v| -v).collect();
        let o = stats(&x, &neg).unwrap();
        assert_eq!(o.mid_db, f64::NEG_INFINITY);
        near(o.side_db, -3.0103, 1e-3, "side");
        assert_eq!(o.width_db, f64::INFINITY);
        // One channel only: mid and side are equal, 6 dB under the channel.
        let one = stats(&x, &silent).unwrap();
        near(one.width_db, 0.0, 1e-9, "width of one channel");
        near(one.mid_db, one.left_db - 6.0206, 1e-3, "mid of one channel");
        assert!(one.correlation.is_none());
        // Side 12 dB under mid: l = m + s, r = m - s.
        let mid = tone(300.0, 0.5, 1.0, 48_000, 0.0);
        let side: Vec<f32> = tone(700.0, 0.5 * 10f64.powf(-12.0 / 20.0), 1.0, 48_000, 0.0);
        let l: Vec<f32> = mid.iter().zip(&side).map(|(m, s)| m + s).collect();
        let r: Vec<f32> = mid.iter().zip(&side).map(|(m, s)| m - s).collect();
        near(
            stats(&l, &r).unwrap().width_db,
            -12.0,
            0.01,
            "constructed width",
        );
    }

    #[test]
    fn balance_runs_from_left_to_right() {
        let x = tone(500.0, 0.5, 1.0, 48_000, 0.0);
        let silent = vec![0.0f32; x.len()];
        let left = stats(&x, &silent).unwrap();
        near(left.balance, -1.0, 1e-12, "hard left");
        assert_eq!(left.balance_db, f64::NEG_INFINITY);
        near(
            stats(&silent, &x).unwrap().balance,
            1.0,
            1e-12,
            "hard right",
        );
        near(stats(&x, &x).unwrap().balance, 0.0, 1e-12, "centre");
        let quiet: Vec<f32> = x.iter().map(|v| v * 0.5).collect();
        let s = stats(&x, &quiet).unwrap();
        near(s.balance_db, -6.0206, 1e-3, "right 6 dB under left");
        near(s.balance, -1.0 / 3.0, 1e-9, "balance");
        let z = stats(&silent, &silent).unwrap();
        assert_eq!((z.balance, z.correlation), (0.0, None));
        assert!(z.width_db.is_nan());
    }

    #[test]
    fn mono_lies_on_the_mid_axis() {
        let x = tone(220.0, 0.8, 0.5, 48_000, 0.3);
        for p in goniometer(&x, &x, 1) {
            assert_eq!(p.x, 0.0);
        }
        // Left only on the diagonal, right only on the other; opposite
        // polarity on the side axis.
        let p = point(1.0, 0.0);
        assert_eq!((p.x, p.y), (0.5, 0.5));
        let p = point(0.0, 1.0);
        assert_eq!((p.x, p.y), (-0.5, 0.5));
        let p = point(0.7, -0.7);
        assert_eq!((p.x, p.y), (0.7, 0.0));
        // Full scale stays in the unit square.
        let n = white_noise(48_000, 0.5, 1.0, 3);
        let m = white_noise(48_000, 0.5, 1.0, 4);
        assert!(goniometer(&n, &m, 1)
            .iter()
            .all(|p| p.x.abs() <= 1.0 && p.y.abs() <= 1.0));
    }

    #[test]
    fn goniometer_decimation() {
        let x = white_noise(48_000, 1.0, 0.5, 1);
        assert_eq!(goniometer(&x, &x, 0).len(), 48_000);
        assert_eq!(goniometer(&x, &x, 10).len(), 4800);
        assert_eq!(goniometer(&x, &x, 10)[1], point(x[10], x[10]));
        for max in [1usize, 100, 1000, 47_999, 48_000, 100_000] {
            let g = goniometer_at_most(&x, &x, max);
            assert!(!g.is_empty() && g.len() <= max, "{max}: {}", g.len());
        }
        assert_eq!(goniometer_at_most(&x, &x, 0).len(), 48_000);
        // The shorter channel sets the length.
        assert_eq!(goniometer(&x[..100], &x, 1).len(), 100);
    }

    #[test]
    fn the_series_follows_a_change_of_image() {
        // 1 s mono, then 1 s opposite polarity.
        let x = white_noise(48_000, 2.0, 0.5, 5);
        let mut r = x.clone();
        for v in &mut r[48_000..] {
            *v = -*v;
        }
        let s = series(&x, &r, 48_000, 0.4, 0.1);
        // Windows end at 0.4, 0.5, ..., 2.0.
        assert_eq!(s.len(), 17);
        near(s[0].time_s, 0.4, 1e-12, "first");
        near(s[1].time_s, 0.5, 1e-12, "hop");
        near(s[0].stats.correlation.unwrap(), 1.0, 1e-9, "start");
        near(s[16].stats.correlation.unwrap(), -1.0, 1e-9, "end");
        // The window ending at 1.0 s is entirely mono, the next one is not.
        near(
            s[6].stats.correlation.unwrap(),
            1.0,
            1e-9,
            "before the switch",
        );
        assert!(s[7].stats.correlation.unwrap() < 1.0);
        assert!(series(&x[..100], &r, 48_000, 0.4, 0.1).is_empty());
    }

    #[test]
    fn empty_input_has_no_stats() {
        assert!(stats(&[], &[1.0]).is_none());
        assert!(correlation(&[], &[]).is_none());
    }
}
