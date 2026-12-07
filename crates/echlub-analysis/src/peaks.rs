//! Spectral peaks: the tones that stand out of a [`Spectrum`], each placed
//! between bins by a parabola through the log magnitudes of the bin and
//! its neighbours (exact for a Gaussian peak, within a few hundredths of a
//! bin for Hann and Blackman-Harris once the spectrum is zero padded).
//!
//! A peak counts when it rises `min_prominence_db` over the local floor,
//! is within `range_db` of the loudest bin, and is not where a louder
//! peak's window leaks (see [`crate::window::Window::leakage_db`]) or a
//! ripple on its skirt (no 6 dB valley between them). The
//! local floor is the median level within `span_frame_bins` frame bins,
//! but at least `min_span_hz`, on each side (the largest of 20 000 bins of
//! white noise stands about 12 dB over it). The floor in hertz matters for
//! long recordings: a decaying tone's peak is about `sigma / pi` Hz wide
//! however fine the bins, and a floor taken inside its skirt would hide it.

use crate::spectrum::Spectrum;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// Keep at most this many, loudest first.
    pub max_peaks: usize,
    /// Height over the local median level, dB.
    pub min_prominence_db: f64,
    /// Ignore peaks more than this under the loudest bin.
    pub range_db: f64,
    pub min_hz: f64,
    pub max_hz: f64,
    /// Half-width of the stretch the local median is taken over, in bins
    /// of the unpadded frame...
    pub span_frame_bins: f64,
    /// ...and at least this many hertz.
    pub min_span_hz: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            max_peaks: 20,
            min_prominence_db: 15.0,
            range_db: 80.0,
            min_hz: 0.0,
            max_hz: f64::INFINITY,
            span_frame_bins: 16.0,
            min_span_hz: 50.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Peak {
    pub freq_hz: f64,
    /// Interpolated sine peak amplitude (linear, full scale = 1).
    pub amplitude: f64,
    pub level_db: f64,
    pub prominence_db: f64,
}

/// The peaks of `spec`, loudest first.
pub fn find(spec: &Spectrum, s: &Settings) -> Vec<Peak> {
    let db = spec.db();
    let n = db.len();
    if n < 3 {
        return Vec::new();
    }
    let top = db.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let floor = top - s.range_db;
    let span_hz = (s.span_frame_bins * spec.frame_bin_hz).max(s.min_span_hz);
    let span = ((span_hz / spec.bin_hz).round() as usize).max(2);
    let local_floor = median_floor(&db, span);
    let lo = ((s.min_hz / spec.bin_hz).ceil().max(1.0) as usize).min(n - 1);
    let hi = if s.max_hz.is_finite() {
        ((s.max_hz / spec.bin_hz).floor() as usize).min(n - 2)
    } else {
        n - 2
    };
    let mut out = Vec::new();
    for k in lo..=hi.max(lo).min(n - 2) {
        let v = db[k];
        // A plateau counts once, at its left end.
        if v < floor || v <= db[k - 1] || v < db[k + 1] {
            continue;
        }
        let prominence = v - local_floor(k);
        if prominence < s.min_prominence_db {
            continue;
        }
        let (a, b, c) = (db[k - 1], v, db[k + 1]);
        let den = a - 2.0 * b + c;
        let (offset, level) = if den < 0.0 {
            let p = (0.5 * (a - c) / den).clamp(-0.5, 0.5);
            (p, b - 0.25 * (a - c) * p)
        } else {
            (0.0, b)
        };
        out.push((
            Peak {
                freq_hz: spec.freq(k as f64 + offset),
                amplitude: 10f64.powf(level / 20.0),
                level_db: level,
                prominence_db: prominence,
            },
            k,
        ));
    }
    out.sort_by(|x, y| y.0.level_db.total_cmp(&x.0.level_db));
    // A peak is dropped as part of a louder one when it is no more than
    // 3 dB over the louder one's sidelobe envelope (window leakage), or
    // when the spectrum between them never dips `VALLEY_DB` under it (a
    // ripple on the louder one's skirt: a decaying tone's peak in a long
    // window has them).
    let mut kept: Vec<(Peak, usize)> = Vec::new();
    for (p, k) in out {
        let masked = kept.iter().any(|(q, kq)| {
            let d = (p.freq_hz - q.freq_hz) / spec.frame_bin_hz;
            let leak = p.level_db <= q.level_db + spec.window.leakage_db(d) + 3.0;
            let (a, b) = if k < *kq { (k, *kq) } else { (*kq, k) };
            leak || db[a..=b].iter().all(|&v| v > p.level_db - VALLEY_DB)
        });
        if !masked {
            kept.push((p, k));
            if kept.len() == s.max_peaks {
                break;
            }
        }
    }
    kept.into_iter().map(|(p, _)| p).collect()
}

/// How far the spectrum must dip between two peaks, under the softer one,
/// for them to count as two.
const VALLEY_DB: f64 = 6.0;

/// The median of `db` within `span` bins of each bin, taken on a grid a
/// quarter span apart and interpolated between (a few passes over the
/// spectrum, whatever the span).
fn median_floor(db: &[f64], span: usize) -> impl Fn(usize) -> f64 {
    let n = db.len();
    let step = (span / 4).max(1);
    let mut scratch = Vec::with_capacity(2 * span + 1);
    let grid: Vec<f64> = (0..n.div_ceil(step) + 1)
        .map(|g| {
            let k = (g * step).min(n - 1);
            scratch.clear();
            scratch.extend_from_slice(&db[k.saturating_sub(span)..(k + span + 1).min(n)]);
            let mid = scratch.len() / 2;
            *scratch.select_nth_unstable_by(mid, f64::total_cmp).1
        })
        .collect();
    move |k: usize| {
        let g = k / step;
        let t = (k % step) as f64 / step as f64;
        let b = grid[(g + 1).min(grid.len() - 1)];
        grid[g] + t * (b - grid[g])
    }
}

/// The loudest peak within `cents` of `near_hz`, if any stands out there.
pub fn nearest(spec: &Spectrum, near_hz: f64, cents: f64, min_prominence_db: f64) -> Option<Peak> {
    let r = 2f64.powf(cents / 1200.0);
    find(
        spec,
        &Settings {
            max_peaks: 1,
            min_prominence_db,
            range_db: f64::INFINITY,
            min_hz: near_hz / r,
            max_hz: near_hz * r,
            ..Settings::default()
        },
    )
    .into_iter()
    .next()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spectrum::{amp_db, Settings as SpecSettings};
    use crate::testsignal::white_noise;
    use crate::window::Window;

    fn tones(sr: u32, secs: f64, parts: &[(f64, f64)]) -> Vec<f32> {
        let n = (secs * sr as f64) as usize;
        (0..n)
            .map(|i| {
                let t = i as f64 / sr as f64;
                parts
                    .iter()
                    .map(|&(f, a)| a * (std::f64::consts::TAU * f * t).sin())
                    .sum::<f64>() as f32
            })
            .collect()
    }

    #[test]
    fn finds_tones_to_a_hundredth_of_a_hertz() {
        let sr = 48_000;
        let mut x = tones(sr, 1.0, &[(440.0, 0.5), (1001.3, 0.1), (3333.3, 0.01)]);
        for (v, n) in x.iter_mut().zip(white_noise(sr, 1.0, 1e-4, 3)) {
            *v += n;
        }
        for w in [Window::Hann, Window::BlackmanHarris] {
            let spec = Spectrum::of(
                &x,
                sr,
                &SpecSettings {
                    window: w,
                    zero_pad: 8,
                },
            )
            .unwrap();
            let p = find(&spec, &Settings::default());
            assert_eq!(p.len(), 3, "{w:?}: {p:?}");
            for (got, (f, a)) in p.iter().zip([(440.0, 0.5), (1001.3, 0.1), (3333.3, 0.01)]) {
                assert!(
                    (got.freq_hz - f).abs() < 0.01,
                    "{w:?}: {} vs {f}",
                    got.freq_hz
                );
                assert!(
                    (got.level_db - amp_db(a)).abs() < 0.05,
                    "{w:?}: {} dB",
                    got.level_db
                );
            }
        }
    }

    #[test]
    fn decaying_tones_in_a_long_recording_stand_out() {
        // 4 s of tones dying at 8/s: each peak is ~2.5 Hz wide, many bins.
        let sr = 48_000;
        let n = 4 * sr as usize;
        let noise = white_noise(sr, 4.0, 1e-4, 13);
        let x: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f64 / sr as f64;
                let ring: f64 = [(312.5, 0.5), (646.0, 0.3), (1018.0, 0.2)]
                    .iter()
                    .map(|&(f, a)| a * (-8.0 * t).exp() * (std::f64::consts::TAU * f * t).sin())
                    .sum();
                (ring + noise[i] as f64) as f32
            })
            .collect();
        let spec = Spectrum::of(&x, sr, &SpecSettings::default()).unwrap();
        let mut p = find(&spec, &Settings::default());
        p.sort_by(|a, b| a.freq_hz.total_cmp(&b.freq_hz));
        assert_eq!(p.len(), 3, "{p:?}");
        for (got, f) in p.iter().zip([312.5, 646.0, 1018.0]) {
            assert!((got.freq_hz - f).abs() < 0.05, "{} vs {f}", got.freq_hz);
        }
    }

    #[test]
    fn noise_has_no_prominent_peaks_and_ranges_filter() {
        let sr = 48_000;
        let x = white_noise(sr, 1.0, 0.1, 9);
        let spec = Spectrum::of(&x, sr, &SpecSettings::default()).unwrap();
        let p = find(&spec, &Settings::default());
        assert!(p.is_empty(), "{p:?}");

        let x = tones(sr, 0.5, &[(500.0, 0.5), (2000.0, 0.5)]);
        let spec = Spectrum::of(&x, sr, &SpecSettings::default()).unwrap();
        let p = find(
            &spec,
            &Settings {
                min_hz: 1000.0,
                ..Settings::default()
            },
        );
        assert_eq!(p.len(), 1);
        assert!((p[0].freq_hz - 2000.0).abs() < 0.05);
        let q = nearest(&spec, 505.0, 50.0, 10.0).unwrap();
        assert!((q.freq_hz - 500.0).abs() < 0.05);
    }
}
