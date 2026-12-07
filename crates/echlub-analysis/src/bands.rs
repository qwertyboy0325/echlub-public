//! Fractional-octave band levels (octave, third-octave, ...): the power of
//! a [`Spectrum`] summed between each band's edges.
//!
//! Centres and edges follow IEC 61260-1 (base 10: `G = 10^(3/10)`, the
//! exact centres `1000 * G^(x/b)` for odd `b`, `1000 * G^((2x+1)/(2b))` for
//! even `b`, edges a half band either side), so the bands line up with a
//! sound level meter's. The filtering is not a meter's: a bin belongs to a
//! band when its centre falls between the edges, a brick-wall response
//! instead of the standard's filter shapes. Narrow low bands hold few
//! bins; [`Band::bins`] says how many, and under about four the level
//! depends on where the bins happen to fall.

use crate::spectrum::{power_db, Spectrum};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Band {
    /// Exact centre (base 10), Hz.
    pub centre_hz: f64,
    /// The rounded name the standards print (1000, 1250, 31.5, ...).
    pub nominal_hz: f64,
    pub lo_hz: f64,
    pub hi_hz: f64,
    /// Mean square in the band, full-scale sine = 1/2.
    pub power: f64,
    /// [`Band::power`] in dB, full-scale sine = 0.
    pub level_db: f64,
    pub bins: usize,
}

/// The octave ratio, base 10.
const G: f64 = 1.995_262_314_968_879_5; // 10^(3/10)

/// Band centres for `1/fraction` octave between `min_hz` and `max_hz`
/// (each centre inside the range), ascending.
pub fn centres(fraction: u32, min_hz: f64, max_hz: f64) -> Vec<f64> {
    let b = fraction.max(1) as f64;
    let at = |x: i32| {
        if fraction % 2 == 1 {
            1000.0 * G.powf(x as f64 / b)
        } else {
            1000.0 * G.powf((2.0 * x as f64 + 1.0) / (2.0 * b))
        }
    };
    let mut out = Vec::new();
    for x in -400..=400 {
        let c = at(x);
        if c >= min_hz && c <= max_hz {
            out.push(c);
        }
    }
    out
}

/// Band levels of `spec` for `1/fraction` octave bands whose centres lie
/// between `min_hz` and `max_hz` (bands reaching past Nyquist are left out).
pub fn levels(spec: &Spectrum, fraction: u32, min_hz: f64, max_hz: f64) -> Vec<Band> {
    let half = G.powf(1.0 / (2.0 * fraction.max(1) as f64));
    let nyquist = spec.sample_rate as f64 / 2.0;
    centres(fraction, min_hz, max_hz)
        .into_iter()
        .filter(|c| c * half <= nyquist)
        .map(|c| {
            let (lo, hi) = (c / half, c * half);
            let (a, b) = spec.bin_range(lo, hi);
            let power = spec.band_power(lo, hi);
            Band {
                centre_hz: c,
                nominal_hz: nominal(c),
                lo_hz: lo,
                hi_hz: hi,
                power,
                level_db: power_db(power),
                bins: b - a,
            }
        })
        .collect()
}

/// The preferred-number name of a band centre: three significant figures,
/// with the standard's exceptions (31.5 not 31.6, 63 not 63.1, ...).
pub fn nominal(centre_hz: f64) -> f64 {
    // R10 preferred numbers (IEC 61260 / ISO 266) for one decade.
    const R10: [f64; 10] = [1.0, 1.25, 1.6, 2.0, 2.5, 3.15, 4.0, 5.0, 6.3, 8.0];
    let decade = centre_hz.log10().floor();
    let scale = 10f64.powf(decade);
    let m = centre_hz / scale;
    let best = R10
        .iter()
        .chain(std::iter::once(&10.0))
        .copied()
        .min_by(|a, b| (a.ln() - m.ln()).abs().total_cmp(&(b.ln() - m.ln()).abs()))
        .unwrap_or(1.0);
    // Off the R10 grid (sixth-octave and finer): three significant figures.
    if ((best.ln() - m.ln()).abs()) < 0.02 {
        best * scale
    } else {
        let p = 10f64.powf(decade - 2.0);
        (centre_hz / p).round() * p
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spectrum::Settings;
    use crate::testsignal::white_noise;

    #[test]
    fn third_octave_centres_are_the_standard_ones() {
        let c = centres(3, 19.0, 20_500.0);
        let names: Vec<f64> = c.iter().map(|&f| nominal(f)).collect();
        assert_eq!(c.len(), 31);
        assert_eq!(names[0], 20.0);
        assert!(names.contains(&31.5) && names.contains(&63.0) && names.contains(&1000.0));
        assert_eq!(*names.last().unwrap(), 20_000.0);
        assert!((c[17] - 1000.0).abs() < 1e-9 && (c[18] - 1258.925411794167).abs() < 1e-6);
        let o = centres(1, 20.0, 20_000.0);
        assert_eq!(
            o.iter().map(|&f| nominal(f)).collect::<Vec<_>>(),
            vec![31.5, 63.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16_000.0]
        );
    }

    #[test]
    fn a_sine_lands_in_its_band_and_noise_spreads_by_bandwidth() {
        let sr = 48_000;
        let x: Vec<f32> = (0..sr as usize)
            .map(|i| (std::f64::consts::TAU * 1000.0 * i as f64 / sr as f64).sin() as f32)
            .collect();
        let spec = Spectrum::of(&x, sr, &Settings::default()).unwrap();
        let b = levels(&spec, 3, 20.0, 20_000.0);
        let k = b.iter().position(|b| b.nominal_hz == 1000.0).unwrap();
        assert!(b[k].level_db.abs() < 0.01, "{}", b[k].level_db);
        assert!(b[k - 1].level_db < -60.0 && b[k + 1].level_db < -60.0);

        // White noise: each octave holds power in proportion to its width.
        let x = white_noise(sr, 5.0, 0.5, 11);
        let spec = Spectrum::of(&x, sr, &Settings::default()).unwrap();
        let o = levels(&spec, 1, 200.0, 10_000.0);
        for w in o.windows(2) {
            let step = w[1].level_db - w[0].level_db;
            assert!((step - 3.01).abs() < 0.75, "{step}");
        }
    }
}
