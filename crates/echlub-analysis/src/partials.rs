//! The partials of a ringing tone (a plucked string, a struck bar) and how
//! far stiffness bends them sharp of whole multiples.
//!
//! A stiff string's partials follow (Fletcher 1964)
//!
//! ```text
//! f_n = n * f0 * sqrt(1 + B * n^2)
//! ```
//!
//! where `f0` is the fundamental the same string would have without
//! stiffness and `B` the inharmonicity coefficient. [`analyse`] finds the
//! partials one by one in a zero-padded spectrum, predicting each from the
//! ones already found, and fits `f0` and `B` by least squares on
//! `(f_n / n)^2 = f0^2 + f0^2 * B * n^2`, a straight line in `n^2`.
//!
//! `f0` here is the fitted one. With clamped ends the whole series is
//! raised by a further factor that does not depend on `n` and so is folded
//! into this `f0`; [`crate::string`] takes it out.
//!
//! Not for an audio callback (allocates).

use echlub_dsp::fft::Fft;
use echlub_dsp::math;

/// How [`analyse`] looks for partials.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// Partials to look for (1 = the fundamental only).
    pub max_partials: usize,
    /// Search this many cents either side of each predicted partial (never
    /// more than a quarter of the spacing between partials).
    pub search_cents: f64,
    /// A peak this many dB under the strongest partial found is not taken.
    pub range_db: f64,
    /// A peak must stand this many dB over the median of its search window.
    pub prominence_db: f64,
    /// Give up after this many partials in a row are not found.
    pub max_misses: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            max_partials: 16,
            search_cents: 80.0,
            range_db: 60.0,
            prominence_db: 10.0,
            max_misses: 3,
        }
    }
}

/// One partial found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Partial {
    /// 1 = the fundamental.
    pub number: usize,
    pub freq_hz: f64,
    /// Peak amplitude in dB, full-scale sine = 0 (a decaying tone reads as
    /// its mean level over the segment).
    pub level_db: f64,
}

/// What [`analyse`] found.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub partials: Vec<Partial>,
    /// The fitted `f0` (see the module notes). With fewer than three
    /// partials: the first partial's frequency.
    pub f0_hz: f64,
    /// The fitted `B`; `None` with fewer than three partials.
    pub inharmonicity: Option<f64>,
    /// RMS distance of the partials from the fitted series, cents.
    pub fit_error_cents: f64,
    /// Spacing of the spectrum's bins after zero padding, Hz (the peaks
    /// are interpolated between them).
    pub bin_hz: f64,
}

impl Report {
    /// Frequency of partial `n` on the fitted series.
    pub fn predicted_hz(&self, n: usize) -> f64 {
        series(self.f0_hz, self.inharmonicity.unwrap_or(0.0), n)
    }
}

fn series(f0: f64, b: f64, n: usize) -> f64 {
    let n = n as f64;
    n * f0 * (1.0 + b.max(0.0) * n * n).sqrt()
}

/// Least-squares `(f0, B)` from `(n, f_n)` pairs; needs two distinct `n`.
pub fn fit(points: &[(usize, f64)]) -> Option<(f64, f64)> {
    if points.len() < 2 {
        return None;
    }
    let m = points.len() as f64;
    let (mut sx, mut sy, mut sxx, mut sxy) = (0.0, 0.0, 0.0, 0.0);
    for &(n, f) in points {
        let x = (n * n) as f64;
        let y = (f / n as f64).powi(2);
        sx += x;
        sy += y;
        sxx += x * x;
        sxy += x * y;
    }
    let den = m * sxx - sx * sx;
    if den.abs() < 1e-12 {
        return None;
    }
    let slope = (m * sxy - sx * sy) / den;
    let intercept = (sy - slope * sx) / m;
    if intercept <= 0.0 {
        return None;
    }
    Some((intercept.sqrt(), slope / intercept))
}

/// A magnitude spectrum in dB (full-scale sine = 0), bins `0..n/2`.
#[derive(Debug, Clone, PartialEq)]
pub struct Spectrum {
    pub db: Vec<f64>,
    /// Bin spacing, Hz.
    pub bin_hz: f64,
}

impl Spectrum {
    /// The spectrum of `x`: Hann window over the whole of it, zero padded
    /// four times (at least), so interpolated peaks sit within a small
    /// fraction of a bin. `None` under 64 samples.
    pub fn of(x: &[f32], sample_rate: u32) -> Option<Spectrum> {
        let len = x.len();
        if len < 64 || sample_rate == 0 {
            return None;
        }
        let n = (len.next_power_of_two() * 4).min(1 << 22);
        let used = len.min(n);
        let window: Vec<f64> = (0..used)
            .map(|i| 0.5 - 0.5 * math::cos(std::f64::consts::TAU * i as f64 / (used - 1) as f64))
            .collect();
        let gain = 2.0 / window.iter().sum::<f64>();
        let mut re = vec![0.0; n];
        let mut im = vec![0.0; n];
        for i in 0..used {
            re[i] = x[i] as f64 * window[i];
        }
        Fft::new(n).run(&mut re, &mut im, false);
        let db = (0..n / 2)
            .map(|k| {
                let mag = (re[k] * re[k] + im[k] * im[k]).sqrt() * gain;
                20.0 * mag.max(1e-12).log10()
            })
            .collect();
        Some(Spectrum {
            db,
            bin_hz: sample_rate as f64 / n as f64,
        })
    }

    /// `points` values covering `0..max_hz`, each the loudest bin it spans
    /// (for drawing: peaks survive the reduction).
    pub fn reduced(&self, max_hz: f64, points: usize) -> Vec<f64> {
        let last = ((max_hz / self.bin_hz) as usize).clamp(1, self.db.len());
        let points = points.clamp(1, last);
        (0..points)
            .map(|i| {
                let (a, b) = (
                    i * last / points,
                    ((i + 1) * last / points).max(i * last / points + 1),
                );
                self.db[a..b.min(last)]
                    .iter()
                    .copied()
                    .fold(f64::NEG_INFINITY, f64::max)
            })
            .collect()
    }
}

/// The partials of `x` (one ringing tone, its attack best left out), the
/// fundamental near `f1_guess_hz` (within `search_cents`; a pitch tracker's
/// reading is close enough). `None` when the segment is too short or no
/// peak stands out near the guess.
pub fn analyse(x: &[f32], sample_rate: u32, f1_guess_hz: f64, s: &Settings) -> Option<Report> {
    analyse_spectrum(&Spectrum::of(x, sample_rate)?, sample_rate, f1_guess_hz, s)
}

/// [`analyse`] on a spectrum already made.
pub fn analyse_spectrum(
    spec: &Spectrum,
    sample_rate: u32,
    f1_guess_hz: f64,
    s: &Settings,
) -> Option<Report> {
    if sample_rate == 0 || f1_guess_hz <= 0.0 || spec.db.len() < 4 {
        return None;
    }
    let sr = sample_rate as f64;
    let db = &spec.db;
    let half = db.len();
    let bin_hz = spec.bin_hz;
    let mut found: Vec<Partial> = Vec::new();
    let mut strongest = f64::NEG_INFINITY;
    let mut misses = 0;
    for p in 1..=s.max_partials.max(1) {
        let (f0, b) = match fit(&found
            .iter()
            .map(|q| (q.number, q.freq_hz))
            .collect::<Vec<_>>())
        {
            Some((f0, b)) => (f0, b.max(0.0)),
            None => match found.first() {
                Some(q) => (q.freq_hz / q.number as f64, 0.0),
                None => (f1_guess_hz, 0.0),
            },
        };
        let predicted = series(f0, b, p);
        if predicted >= 0.45 * sr {
            break;
        }
        let spacing = series(f0, b, p + 1) - predicted;
        let reach = (predicted * (2f64.powf(s.search_cents / 1200.0) - 1.0)).min(0.25 * spacing);
        let lo = (((predicted - reach) / bin_hz).floor() as usize).max(1);
        let hi = (((predicted + reach) / bin_hz).ceil() as usize).min(half - 2);
        let peak = if hi > lo {
            pick_peak(db, lo, hi, s.prominence_db)
        } else {
            None
        };
        let accepted = peak.and_then(|(k, level)| {
            let freq = k * bin_hz;
            (level >= strongest - s.range_db).then_some(Partial {
                number: p,
                freq_hz: freq,
                level_db: level,
            })
        });
        match accepted {
            Some(q) => {
                strongest = strongest.max(q.level_db);
                found.push(q);
                misses = 0;
            }
            None => {
                if p == 1 {
                    return None;
                }
                misses += 1;
                if misses >= s.max_misses {
                    break;
                }
            }
        }
    }

    let points: Vec<(usize, f64)> = found.iter().map(|q| (q.number, q.freq_hz)).collect();
    let (f0_hz, inharmonicity) = match (points.len() >= 3).then(|| fit(&points)).flatten() {
        Some((f0, b)) => (f0, Some(b)),
        None => (found[0].freq_hz / found[0].number as f64, None),
    };
    let report = Report {
        partials: found,
        f0_hz,
        inharmonicity,
        fit_error_cents: 0.0,
        bin_hz,
    };
    let err = (report
        .partials
        .iter()
        .map(|q| (1200.0 * (q.freq_hz / report.predicted_hz(q.number)).log2()).powi(2))
        .sum::<f64>()
        / report.partials.len() as f64)
        .sqrt();
    Some(Report {
        fit_error_cents: err,
        ..report
    })
}

/// The highest local maximum in `db[lo..=hi]` that stands `prominence_db`
/// over the window's median: (interpolated bin, interpolated level).
fn pick_peak(db: &[f64], lo: usize, hi: usize, prominence_db: f64) -> Option<(f64, f64)> {
    let k = (lo..=hi)
        .filter(|&k| db[k] >= db[k - 1] && db[k] >= db[k + 1])
        .max_by(|&a, &b| db[a].total_cmp(&db[b]))?;
    let mut sorted: Vec<f64> = db[lo..=hi].to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let median = sorted[sorted.len() / 2];
    if db[k] - median < prominence_db {
        return None;
    }
    // Parabola through the peak bin and its neighbours, in dB.
    let (a, b, c) = (db[k - 1], db[k], db[k + 1]);
    let den = a - 2.0 * b + c;
    let d = if den.abs() > 1e-12 {
        (0.5 * (a - c) / den).clamp(-0.5, 0.5)
    } else {
        0.0
    };
    Some((k as f64 + d, b - 0.25 * (a - c) * d))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testsignal::white_noise;
    use std::f64::consts::TAU;

    const SR: u32 = 48_000;

    /// A stiff string's ring: partials on the stiff series at 1/n
    /// amplitude, each decaying (higher ones faster).
    fn ring(f0: f64, b: f64, partials: usize, seconds: f64) -> Vec<f32> {
        let n = (seconds * SR as f64) as usize;
        (0..n)
            .map(|i| {
                let t = i as f64 / SR as f64;
                (1..=partials)
                    .map(|p| {
                        let f = series(f0, b, p);
                        if f >= 0.45 * SR as f64 {
                            return 0.0;
                        }
                        0.3 / p as f64
                            * (-t * (3.0 + p as f64)).exp()
                            * (TAU * f * t + p as f64).sin()
                    })
                    .sum::<f64>() as f32
            })
            .collect()
    }

    #[test]
    fn the_fit_recovers_an_exact_series() {
        let pts: Vec<(usize, f64)> = (1..=8).map(|n| (n, series(300.0, 0.01, n))).collect();
        let (f0, b) = fit(&pts).unwrap();
        assert!(
            (f0 - 300.0).abs() < 1e-6 && (b - 0.01).abs() < 1e-9,
            "{f0} {b}"
        );
    }

    #[test]
    fn finds_a_stiff_strings_f0_and_b() {
        // Roughly a 2 mm steel spoke, 290 mm, ~1000 N: f0 ~344 Hz, B ~0.018.
        for (f0, b) in [(344.0, 0.018), (520.0, 0.004), (200.0, 0.0)] {
            let mut x = ring(f0, b, 12, 0.5);
            for (s, n) in x.iter_mut().zip(white_noise(SR, 0.5, 0.002, 9)) {
                *s += n;
            }
            let r =
                analyse(&x, SR, f0 * (1.0 + b).sqrt() * 1.01, &Settings::default()).expect("found");
            assert!(r.partials.len() >= 8, "{f0}: {} partials", r.partials.len());
            assert!((r.f0_hz / f0 - 1.0).abs() < 5e-4, "{f0}: f0 {}", r.f0_hz);
            let got = r.inharmonicity.unwrap();
            assert!((got - b).abs() < 0.05 * b + 2e-5, "{f0}: B {got} vs {b}");
            assert!(r.fit_error_cents < 1.0, "{f0}: {} cents", r.fit_error_cents);
        }
    }

    #[test]
    fn noise_alone_has_no_partials() {
        let x = white_noise(SR, 0.3, 0.2, 4);
        assert_eq!(analyse(&x, SR, 400.0, &Settings::default()), None);
        assert_eq!(analyse(&[0.0; 32], SR, 400.0, &Settings::default()), None);
    }
}
