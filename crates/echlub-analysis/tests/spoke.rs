//! End to end on synthetic plucks: the hit detector finds each pluck, YIN
//! reads its pitch and the partial fit gives back the tension the signal
//! was made with. Synthetic only: real spokes (coupling to the rim and the
//! crossing spokes, an unknown vibrating length) are not tested here.

use std::f64::consts::TAU;

use echlub_analysis::hits;
use echlub_analysis::partials::{self, Settings};
use echlub_analysis::pitch::{track, YinConfig};
use echlub_analysis::stats::median;
use echlub_analysis::string::{self, Ends};
use echlub_analysis::testsignal::{mix_at, white_noise};

const SR: u32 = 48_000;

/// A pinned stiff wire plucked: partials on the stiff series, 1/n^1.5
/// amplitude, each decaying faster than the one below.
fn pluck(f0: f64, b: f64, seconds: f64) -> Vec<f32> {
    let n = (seconds * SR as f64) as usize;
    (0..n)
        .map(|i| {
            let t = i as f64 / SR as f64;
            let attack = (t / 0.001).min(1.0);
            attack
                * (1..=14)
                    .map(|p| {
                        let f = p as f64 * f0 * (1.0 + b * (p * p) as f64).sqrt();
                        if f > 0.45 * SR as f64 {
                            return 0.0;
                        }
                        0.4 / (p as f64).powf(1.5)
                            * (-t * (4.0 + 1.5 * p as f64)).exp()
                            * (TAU * f * t).sin()
                    })
                    .sum::<f64>()
        })
        .map(|v| v as f32)
        .collect()
}

#[test]
fn three_spokes_in_one_take() {
    let (l, d) = (0.29, 0.002);
    let mu = string::mass_per_length(d, string::STAINLESS_DENSITY);
    let tensions = [800.0, 1000.0, 1200.0];
    let mut take = white_noise(SR, 3.5, 0.001, 11);
    for (i, &t) in tensions.iter().enumerate() {
        let f0 = (t / mu).sqrt() / (2.0 * l);
        let b = string::expected_inharmonicity(string::STEEL_YOUNGS_MODULUS, d, t, l);
        mix_at(&mut take, SR, 0.5 + i as f64, &pluck(f0, b, 0.9));
    }

    let found = hits::detect(&take, SR);
    assert_eq!(
        found.len(),
        3,
        "hits at {:?}",
        found.iter().map(|h| h.time_s).collect::<Vec<_>>()
    );
    let mut yin = YinConfig::voice(SR);
    yin.max_f0_hz = 4000.0;
    for (h, &t) in found.iter().zip(&tensions) {
        assert!(
            (h.time_s - (0.5 + (t - 800.0) / 200.0)).abs() < 0.01,
            "onset {}",
            h.time_s
        );
        let from = ((h.time_s + 0.02) * SR as f64) as usize;
        let seg = &take[from..from + (0.8 * SR as f64) as usize];
        let pitches: Vec<f64> = track(seg, yin, 512, -60.0)
            .iter()
            .filter_map(|f| f.pitch.map(|p| p.f0_hz as f64))
            .collect();
        let guess = median(&pitches).expect("pitched");
        let r = partials::analyse(seg, SR, guess, &Settings::default()).expect("partials");
        let b = r.inharmonicity.expect("B");
        let got = string::tension(l, mu, string::flexible_f0(r.f0_hz, b, Ends::Pinned));
        assert!(
            (got / t - 1.0).abs() < 0.002,
            "{t} N read as {got:.1} N (B {b:.5})"
        );
        // The first partial alone, as an ideal string, reads high.
        let naive = string::tension(l, mu, r.partials[0].freq_hz);
        assert!(naive > t * 1.01, "naive {naive:.1} vs {t}");
    }
}
