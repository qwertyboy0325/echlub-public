//! Loudness against signals whose values are known (EBU Tech 3341 and
//! 3342 cases that can be generated in code) and against an independent
//! step-by-step implementation of the same equations (direct-form
//! biquads, 100 ms steps, four-step windows).

use super::*;
use std::f64::consts::{PI, TAU};

fn sine(hz: f64, db: f64, secs: f64, rate: u32) -> Vec<f32> {
    let a = 10f64.powf(db / 20.0);
    let n = (secs * rate as f64).round() as usize;
    (0..n)
        .map(|i| (a * (TAU * hz * i as f64 / rate as f64).sin()) as f32)
        .collect()
}

fn near(got: f64, want: f64, tol: f64, what: &str) {
    assert!(
        (got - want).abs() <= tol,
        "{what}: {got} (want {want} within {tol})"
    );
}

fn stereo(x: &[f32]) -> Report {
    measure(&[x, x], 48_000, &Settings::default()).unwrap()
}

fn both(x: &[f32], rate: u32) -> Report {
    measure(&[x, x], rate, &Settings::default()).unwrap()
}

/// Gain of a biquad (`b`, `a` with `a0 = 1`) at `hz`, dB.
fn gain_db(b: [f64; 3], a: [f64; 2], hz: f64, rate: u32) -> f64 {
    let w = TAU * hz / rate as f64;
    let (c1, s1, c2, s2) = (w.cos(), w.sin(), (2.0 * w).cos(), (2.0 * w).sin());
    let num = (b[0] + b[1] * c1 + b[2] * c2, -(b[1] * s1 + b[2] * s2));
    let den = (1.0 + a[0] * c1 + a[1] * c2, -(a[0] * s1 + a[1] * s2));
    20.0 * ((num.0 * num.0 + num.1 * num.1) / (den.0 * den.0 + den.1 * den.1))
        .sqrt()
        .log10()
}

#[test]
fn the_weighting_at_48_khz_is_the_published_table() {
    // ITU-R BS.1770-4 Table 1 and 2.
    let [(sb, sa), (hb, ha)] = k_weighting_coefficients(48_000);
    let table_b = [1.53512485958697, -2.69169618940638, 1.19839281085285];
    let table_a = [-1.69065929318241, 0.73248077421585];
    for i in 0..3 {
        near(sb[i], table_b[i], 1e-8, "shelf b");
    }
    for i in 0..2 {
        near(sa[i], table_a[i], 1e-8, "shelf a");
    }
    assert_eq!(hb, [1.0, -2.0, 1.0]);
    near(ha[0], -1.99004745483398, 1e-8, "high-pass a1");
    near(ha[1], 0.99007225036621, 1e-8, "high-pass a2");
}

#[test]
fn the_weighting_is_designed_for_the_rate() {
    // +0.691 dB at 997 Hz (the constant of the formula; exactly so at
    // 48 kHz, within 0.03 dB at the others (0.664 dB at 192 kHz), where the fitted analogue
    // prototype is all there is), a high shelf of about +4 dB well above
    // 2 kHz, rejection under 38 Hz.
    for rate in [44_100u32, 48_000, 88_200, 96_000, 192_000] {
        let [(sb, sa), (hb, ha)] = k_weighting_coefficients(rate);
        let total = |hz: f64| gain_db(sb, sa, hz, rate) + gain_db(hb, ha, hz, rate);
        near(total(997.0), 0.691, 0.03, &format!("997 Hz at {rate}"));
        near(total(10_000.0), 4.0, 0.7, &format!("10 kHz at {rate}"));
        assert!(total(20.0) < -4.0, "{rate}: {}", total(20.0));
    }
    // The design differs between rates, so a 48 kHz table cannot stand in
    // for 44.1 kHz.
    assert_ne!(
        k_weighting_coefficients(44_100)[0].0,
        k_weighting_coefficients(48_000)[0].0
    );
}

#[test]
fn a_stereo_sine_reads_its_level_in_lufs() {
    // Tech 3341 cases 1 to 4: -23 dBFS stereo sine is -23.0 LUFS; the same
    // at the other rates.
    for rate in [44_100u32, 48_000, 96_000] {
        let x = sine(1000.0, -23.0, 25.0, rate);
        let r = both(&x, rate);
        near(
            r.integrated_lufs,
            -23.0,
            0.1,
            &format!("integrated at {rate}"),
        );
        near(*r.momentary.values.last().unwrap(), -23.0, 0.1, "momentary");
        near(
            *r.short_term.values.last().unwrap(),
            -23.0,
            0.1,
            "short-term",
        );
        near(r.momentary_max_lufs, -23.0, 0.1, "momentary max");
        near(r.short_term_max_lufs, -23.0, 0.1, "short-term max");
        near(r.true_peak_dbtp, -23.0, 0.1, "true peak of a sine");
        near(r.sample_peak_dbfs, -23.0, 0.1, "sample peak of a sine");
    }
    // And at other levels.
    near(
        stereo(&sine(1000.0, -33.0, 20.0, 48_000)).integrated_lufs,
        -33.0,
        0.1,
        "-33",
    );
    near(
        stereo(&sine(1000.0, -10.0, 20.0, 48_000)).integrated_lufs,
        -10.0,
        0.1,
        "-10",
    );
}

#[test]
fn a_full_scale_997_hz_stereo_sine_reads_zero_lufs() {
    // Mean square 1/2 per channel, +0.691 dB of weighting, two channels
    // add 3.01 dB: -0.691 + 0.691 + 0 = 0.0 LUFS.
    let x = sine(997.0, 0.0, 10.0, 48_000);
    let r = stereo(&x);
    near(r.momentary.values[10], 0.0, 0.02, "momentary");
    near(r.integrated_lufs, 0.0, 0.02, "integrated");
    near(r.true_peak_dbtp, 0.0, 0.05, "true peak");
}

#[test]
fn mono_is_dual_mono_unless_asked_otherwise() {
    let x = sine(1000.0, -23.0, 10.0, 48_000);
    let dual = measure(&[&x], 48_000, &Settings::default()).unwrap();
    near(
        dual.integrated_lufs,
        -23.0,
        0.1,
        "dual mono = its stereo copy",
    );
    let single = measure(
        &[&x],
        48_000,
        &Settings {
            mono: Mono::Single,
            ..Settings::default()
        },
    )
    .unwrap();
    near(
        single.integrated_lufs,
        -23.0 - 3.0103,
        0.1,
        "single channel",
    );
    // One channel of a stereo pair, the other silent: the literal sum.
    let silent = vec![0.0f32; x.len()];
    let one = measure(&[&x, &silent], 48_000, &Settings::default()).unwrap();
    near(one.integrated_lufs, -23.0 - 3.0103, 0.1, "left only");
}

#[test]
fn silence_and_the_gates() {
    let r = stereo(&vec![0.0; 5 * 48_000]);
    assert_eq!(r.integrated_lufs, f64::NEG_INFINITY);
    assert_eq!(r.true_peak_dbtp, f64::NEG_INFINITY);
    assert_eq!(r.sample_peak_dbfs, f64::NEG_INFINITY);
    assert_eq!(r.momentary_max_lufs, f64::NEG_INFINITY);
    assert!(r.range.is_none());
    // Below the absolute gate nothing is integrated (Tech 3341 case 5 in
    // spirit: -80 LUFS).
    assert_eq!(
        stereo(&sine(1000.0, -80.0, 10.0, 48_000)).integrated_lufs,
        f64::NEG_INFINITY
    );
}

#[test]
fn gating_removes_silence_and_quiet_parts() {
    let tone = sine(1000.0, -23.0, 20.0, 48_000);
    let alone = stereo(&tone).integrated_lufs;
    // Long silence on both sides: the same value (Tech 3341 case 5 / 6).
    // The few blocks that straddle the tone's ends are part silence and
    // above the gates, so the value moves by a few hundredths of a LU.
    let padded = [
        vec![0.0f32; 10 * 48_000],
        tone.clone(),
        vec![0.0; 30 * 48_000],
    ]
    .concat();
    near(
        stereo(&padded).integrated_lufs,
        alone,
        0.1,
        "silence around",
    );
    // A part more than 10 LU below the rest is left out (20 s at -20 and
    // 20 s at -50); the blocks across the join weigh under 0.05 LU.
    let s = [
        sine(1000.0, -20.0, 20.0, 48_000),
        sine(1000.0, -50.0, 20.0, 48_000),
    ]
    .concat();
    let r = stereo(&s);
    near(r.integrated_lufs, -20.0, 0.1, "relative gate");
    near(
        *r.momentary.values.last().unwrap(),
        -50.0,
        0.1,
        "momentary follows the quiet part",
    );
    near(r.momentary_max_lufs, -20.0, 0.1, "max keeps the loud part");
    // 6 LU apart: both count and the powers average (Tech 3341 case 7-ish).
    let s = [
        sine(1000.0, -20.0, 20.0, 48_000),
        sine(1000.0, -26.0, 20.0, 48_000),
    ]
    .concat();
    let p = (1.0 + 10f64.powf(-0.6)) / 2.0;
    near(
        stereo(&s).integrated_lufs,
        -20.0 + 10.0 * p.log10(),
        0.05,
        "both above the relative gate",
    );
}

/// Tech 3341 cases 10 and 13: a tone of one window that does not start on
/// a 100 ms step still reads its full level as the maximum.
#[test]
fn the_maxima_do_not_depend_on_where_a_tone_starts() {
    let quiet = |secs: f64| sine(1000.0, -60.0, secs, 48_000);
    for offset_ms in [0.0, 20.0, 40.0, 60.0, 80.0, 37.5] {
        let s = [
            quiet(offset_ms / 1000.0),
            sine(1000.0, -23.0, 0.4, 48_000),
            quiet(1.0),
        ]
        .concat();
        near(
            stereo(&s).momentary_max_lufs,
            -23.0,
            0.05,
            &format!("momentary, +{offset_ms} ms"),
        );
        let s = [
            quiet(offset_ms / 1000.0 * 7.5),
            sine(1000.0, -23.0, 3.0, 48_000),
            quiet(1.0),
        ]
        .concat();
        near(
            stereo(&s).short_term_max_lufs,
            -23.0,
            0.05,
            &format!("short-term, +{} ms", offset_ms * 7.5),
        );
    }
}

#[test]
fn the_windows_are_400_ms_and_3_s_and_only_full_ones_count() {
    // 5 s of silence, then 1 s of tone: the momentary window at the end is
    // full of it, the short-term one holds a third.
    let s = [vec![0.0f32; 5 * 48_000], sine(1000.0, -20.0, 1.0, 48_000)].concat();
    let r = stereo(&s);
    near(*r.momentary.values.last().unwrap(), -20.0, 0.1, "momentary");
    near(
        *r.short_term.values.last().unwrap(),
        -20.0 + 10.0 * (1.0f64 / 3.0).log10(),
        0.1,
        "short-term",
    );
    // Series times: windows end at 0.4, 0.5, ... and 3.0, 3.1, ...
    near(r.momentary.time_s(0), 0.4, 1e-12, "first momentary");
    near(r.momentary.time_s(1), 0.5, 1e-12, "momentary hop");
    near(r.short_term.time_s(0), 3.0, 1e-12, "first short-term");
    assert_eq!(r.momentary.values.len(), 57);
    assert_eq!(r.short_term.values.len(), 31);
    // Shorter than a window: no value.
    let short = stereo(&sine(1000.0, -20.0, 0.3, 48_000));
    assert!(short.momentary.values.is_empty());
    assert_eq!(short.momentary_max_lufs, f64::NEG_INFINITY);
    assert_eq!(short.integrated_lufs, f64::NEG_INFINITY);
    // The hop is a setting.
    let x = sine(1000.0, -20.0, 5.0, 48_000);
    let r = measure(
        &[&x, &x],
        48_000,
        &Settings {
            hop_s: 0.5,
            ..Settings::default()
        },
    )
    .unwrap();
    near(r.momentary.hop_s, 0.5, 1e-12, "hop");
    assert_eq!(r.momentary.values.len(), 10);
}

#[test]
fn the_true_peak_of_an_intersample_peak_signal_reads_above_the_sample_peak() {
    // A full-scale sine at a quarter of the rate, 45 degrees off the
    // samples: every sample is +-0.7071 (-3.01 dBFS), the wave between
    // them reaches 1.0.
    let x: Vec<f32> = (0..48_000)
        .map(|i| (PI / 2.0 * i as f64 + PI / 4.0).sin() as f32)
        .collect();
    let r = stereo(&x);
    near(r.sample_peak_dbfs, -3.0103, 0.001, "sample peak");
    near(r.true_peak_dbtp, 0.0, 0.1, "true peak");
    assert!(r.true_peak_dbtp > r.sample_peak_dbfs + 2.9);
    near(
        20.0 * true_peak(&x).log10(),
        0.0,
        0.1,
        "single-channel function",
    );
}

#[test]
fn the_true_peak_never_reads_below_the_sample_peak() {
    // 16 kHz at 30 degrees: the interpolation filter droops there and
    // would read about 0.27 dB low without the sample itself.
    let x: Vec<f32> = (0..48_000)
        .map(|i| (0.5 * (TAU / 3.0 * i as f64 + PI / 6.0).sin()) as f32)
        .collect();
    near(stereo(&x).true_peak_dbtp, -6.0206, 0.001, "dBTP");
}

#[test]
fn the_loudness_range_of_a_stepped_signal() {
    let step = |levels: &[f64], secs: f64| -> Vec<f32> {
        levels
            .iter()
            .flat_map(|&l| sine(1000.0, l, secs, 48_000))
            .collect()
    };
    let lra = |x: &[f32]| stereo(x).range.expect("range").lra_lu;
    // Tech 3342 case 1: 20 s at -20 LUFS, 20 s at -30 LUFS: 10 LU (+-1).
    near(lra(&step(&[-20.0, -30.0], 20.0)), 10.0, 0.2, "-20/-30");
    // Case 2: -20 then -15: 5 LU.
    near(lra(&step(&[-20.0, -15.0], 20.0)), 5.0, 0.2, "-20/-15");
    // Case 3: -40 then -20: 20 LU (the quiet part is exactly at the edge of
    // the 20 LU relative gate and counts).
    near(lra(&step(&[-40.0, -20.0], 20.0)), 20.0, 0.2, "-40/-20");
    // Case 4: -50, -35, -20, -35, -50: the -50 parts lie below the gate
    // (more than 20 LU under the mean), 15 LU between the rest.
    near(
        lra(&step(&[-50.0, -35.0, -20.0, -35.0, -50.0], 20.0)),
        15.0,
        0.2,
        "five steps",
    );
    // A steady tone has none.
    near(
        lra(&sine(1000.0, -23.0, 20.0, 48_000).repeat(1)),
        0.0,
        0.01,
        "steady",
    );
    // Shorter than 3 s has no range.
    assert!(stereo(&sine(1000.0, -23.0, 2.9, 48_000)).range.is_none());
    let r = stereo(&step(&[-20.0, -30.0], 20.0)).range.unwrap();
    near(r.high_lufs, -20.0, 0.1, "high");
    near(r.low_lufs, -30.0, 0.1, "low");
}

// ---- cross-check against the step-by-step implementation --------------

/// A plain offline implementation: direct-form biquads, weighted power of
/// both channels in 100 ms steps, blocks of four steps, the two gates.
fn reference_lufs(inter: &[f32], rate: u32) -> f64 {
    struct Df1 {
        b: [f64; 3],
        a: [f64; 2],
        x: [f64; 2],
        y: [f64; 2],
    }
    impl Df1 {
        fn run(&mut self, x0: f64) -> f64 {
            let y0 = self.b[0] * x0 + self.b[1] * self.x[0] + self.b[2] * self.x[1]
                - self.a[0] * self.y[0]
                - self.a[1] * self.y[1];
            self.x = [x0, self.x[0]];
            self.y = [y0, self.y[0]];
            y0
        }
    }
    let mk = || {
        let [(sb, sa), (hb, ha)] = k_weighting_coefficients(rate);
        [
            Df1 {
                b: sb,
                a: sa,
                x: [0.0; 2],
                y: [0.0; 2],
            },
            Df1 {
                b: hb,
                a: ha,
                x: [0.0; 2],
                y: [0.0; 2],
            },
        ]
    };
    let mut w = [mk(), mk()];
    let step = rate as usize / 10;
    let mut steps = Vec::new();
    let mut acc = 0.0;
    for f in 0..inter.len() / 2 {
        for (ch, wc) in w.iter_mut().enumerate() {
            let shelved = wc[0].run(inter[2 * f + ch] as f64);
            let y = wc[1].run(shelved);
            acc += y * y;
        }
        if (f + 1) % step == 0 {
            steps.push(acc / step as f64);
            acc = 0.0;
        }
    }
    let blocks: Vec<f64> = steps
        .windows(4)
        .map(|w| w.iter().sum::<f64>() / 4.0)
        .collect();
    let l = |p: f64| -0.691 + 10.0 * p.log10();
    let abs: Vec<f64> = blocks.iter().copied().filter(|&p| l(p) > -70.0).collect();
    if abs.is_empty() {
        return f64::NEG_INFINITY;
    }
    let rel = l(abs.iter().sum::<f64>() / abs.len() as f64) - 10.0;
    let gated: Vec<f64> = abs.into_iter().filter(|&p| l(p) > rel).collect();
    l(gated.iter().sum::<f64>() / gated.len() as f64)
}

/// A plain offline true peak (the filter's causal form, the sample peak
/// included).
fn reference_true_peak(inter: &[f32]) -> f64 {
    let mut peak = 0.0f64;
    for c in 0..2 {
        let x: Vec<f64> = inter.iter().skip(c).step_by(2).map(|v| *v as f64).collect();
        for n in 11..x.len() {
            peak = peak.max(x[n].abs());
            for ph in &PHASES {
                let s: f64 = ph.iter().enumerate().map(|(k, c)| c * x[n - k]).sum();
                peak = peak.max(s.abs());
            }
        }
    }
    20.0 * peak.log10()
}

fn noise_programme(rate: u32) -> Vec<f32> {
    let mut x = 12345u32;
    let mut rnd = move || {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (x >> 8) as f32 / (1 << 24) as f32 * 2.0 - 1.0
    };
    let mut inter = Vec::new();
    for (secs, gain) in [(6usize, 0.5f32), (6, 0.05), (4, 0.8), (6, 0.002)] {
        for _ in 0..secs * rate as usize {
            let (a, b) = (rnd() * gain, rnd() * gain);
            inter.extend([a, b]);
        }
    }
    inter
}

#[test]
fn it_agrees_with_the_step_by_step_implementation() {
    for rate in [44_100u32, 48_000, 96_000] {
        let inter = noise_programme(rate);
        let r = measure_interleaved(&inter, 2, rate, &Settings::default()).unwrap();
        near(
            r.integrated_lufs,
            reference_lufs(&inter, rate),
            1e-9,
            &format!("integrated at {rate}"),
        );
        near(
            r.true_peak_dbtp,
            reference_true_peak(&inter),
            1e-9,
            &format!("true peak at {rate}"),
        );
        // The sample peak is the largest sample.
        let m = inter.iter().fold(0.0f32, |a, v| a.max(v.abs())) as f64;
        near(r.sample_peak_dbfs, 20.0 * m.log10(), 1e-9, "sample peak");
    }
}

#[test]
fn planar_and_interleaved_agree_and_bad_input_is_refused() {
    let rate = 48_000;
    let l = sine(440.0, -18.0, 5.0, rate);
    let r = sine(660.0, -24.0, 5.0, rate);
    let inter: Vec<f32> = l.iter().zip(&r).flat_map(|(a, b)| [*a, *b]).collect();
    let a = measure(&[&l, &r], rate, &Settings::default()).unwrap();
    let b = measure_interleaved(&inter, 2, rate, &Settings::default()).unwrap();
    assert_eq!(a, b);
    assert!(measure(&[], rate, &Settings::default()).is_none());
    assert!(measure(&[&l, &r, &l], rate, &Settings::default()).is_none());
    assert!(measure(&[&[][..]], rate, &Settings::default()).is_none());
    assert!(measure(&[&l], 100, &Settings::default()).is_none());
    assert!(measure_interleaved(&inter, 0, rate, &Settings::default()).is_none());
}
