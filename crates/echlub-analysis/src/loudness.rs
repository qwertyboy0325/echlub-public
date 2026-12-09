//! Loudness of a buffer after ITU-R BS.1770-4 and EBU R128 (Tech 3341,
//! Tech 3342): momentary, short-term and integrated loudness in LUFS,
//! loudness range in LU, sample peak and true peak.
//!
//! What is measured, and the choices that are not fixed by the standard:
//!
//! - **K-weighting** is the Recommendation's two stages: a high shelf of
//!   about +4 dB above 1.5 kHz, then a high-pass at about 38 Hz. The
//!   Recommendation only tabulates 48 kHz coefficients; here both stages
//!   are derived for the actual sample rate from their analogue
//!   prototypes (shelf `f0`, gain and `Q` as the open-source libebur128
//!   fits them; bilinear transform with the corner pre-warped). At 48 kHz
//!   they equal the published table to 1e-8; at other rates they are what
//!   any BS.1770 meter built this way computes. Gain at 997 Hz is
//!   +0.691 dB at 48 kHz (the constant of the loudness formula) and
//!   within 0.03 dB of it at 44.1 to 192 kHz.
//! - **Channels**: one or two. Stereo sums the weighted powers of left and
//!   right (weights 1). A mono buffer is read as dual mono by default
//!   ([`Mono::Dual`]: the same signal in both channels, so a mono file
//!   reads like its stereo copy); [`Mono::Single`] applies the formula to
//!   the one channel literally (3.01 dB lower). Surround weights are not
//!   implemented.
//! - **Windows** are exact at any rate: the signal is cut into 2.5 ms
//!   steps whose edges are `i * rate / 400` rounded down, and the
//!   400 ms momentary window (160 steps), the 3 s short-term window
//!   (1200 steps) and the gating blocks (400 ms every 100 ms, 75 %
//!   overlap) are sums of whole steps. Only complete windows count: a
//!   buffer shorter than 400 ms has no momentary value and one shorter
//!   than 3 s no short-term value (`-inf` maxima, empty series).
//! - **Series** are sampled every `hop_s` (default 100 ms, rounded to
//!   2.5 ms). A value at time `t` covers the window that ends at `t`.
//! - **Maxima** of momentary and short-term loudness are taken over all
//!   2.5 ms positions, not only the series: on a 100 ms grid alone a
//!   400 ms tone that starts between steps never fills a window and its
//!   maximum reads up to 0.46 LU low (Tech 3341 cases 10 and 13).
//! - **Integrated loudness** gates the 400 ms blocks at -70 LUFS
//!   (absolute), then at 10 LU below the mean of what is left (relative);
//!   blocks must be strictly above the threshold.
//! - **Loudness range** (Tech 3342): the short-term values every 100 ms,
//!   gated at -70 LUFS and at 20 LU below their power mean, then the
//!   distance between the 10th and the 95th percentile (linear
//!   interpolation between ranks; the standard does not fix this, and
//!   the result differs by less than a bin of its histogram form). Needs
//!   at least one short-term value above the gates.
//! - **True peak** is the largest magnitude among the four 4x-oversampled
//!   points per frame from the Recommendation's 12-tap-per-phase FIR
//!   (Annex 2), and the sample itself: that filter's pass band droops
//!   towards 16 kHz and a true peak never reads below the sample peak.
//!   The oversampling is 4x at every rate (the Recommendation allows less
//!   above 48 kHz); a signal's first and last 6 frames are treated as
//!   surrounded by silence.
//!
//! Values that cannot be measured (silence, nothing above a gate) are
//! `f64::NEG_INFINITY`. Not for an audio callback (allocates, works on
//! the whole buffer).

use crate::filter::Biquad;
use crate::stats::percentile;

/// Absolute gate of integrated loudness and of loudness range, LUFS.
pub const ABSOLUTE_GATE_LUFS: f64 = -70.0;
/// Relative gate of integrated loudness, LU below the mean of the blocks
/// above the absolute gate.
pub const RELATIVE_GATE_LU: f64 = -10.0;
/// Relative gate of loudness range, LU below the power mean of the
/// short-term values above the absolute gate.
pub const RANGE_GATE_LU: f64 = -20.0;
/// Constant of the loudness formula, dB.
const OFFSET: f64 = -0.691;

/// Steps per second of the grid every window is a sum of.
const STEPS_PER_S: u64 = 400;
const MOMENTARY_STEPS: usize = 160;
const SHORT_STEPS: usize = 1200;
/// 100 ms in steps: the gating block hop and the range's series hop.
const BLOCK_HOP: usize = 40;

/// How one channel is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mono {
    /// As the same signal on left and right: powers add, +3.01 dB over
    /// the literal formula.
    #[default]
    Dual,
    /// As one channel of weight 1.
    Single,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// Spacing of the momentary and short-term series, seconds (rounded
    /// to 2.5 ms, at least 2.5 ms).
    pub hop_s: f64,
    pub mono: Mono,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            hop_s: 0.1,
            mono: Mono::Dual,
        }
    }
}

/// Loudness values over time.
#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    /// End of the first window, seconds (its length: 0.4 or 3).
    pub first_s: f64,
    /// Seconds between values.
    pub hop_s: f64,
    /// LUFS.
    pub values: Vec<f64>,
}

impl Series {
    /// The end of value `i`'s window, seconds.
    pub fn time_s(&self, i: usize) -> f64 {
        self.first_s + i as f64 * self.hop_s
    }
}

/// Loudness range (Tech 3342).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Range {
    /// 95th minus 10th percentile of the gated short-term values, LU.
    pub lra_lu: f64,
    /// The 10th percentile, LUFS.
    pub low_lufs: f64,
    /// The 95th percentile, LUFS.
    pub high_lufs: f64,
}

/// Everything measured of one buffer.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub rate: u32,
    pub channels: usize,
    /// 400 ms windows, LUFS.
    pub momentary: Series,
    /// 3 s windows, LUFS.
    pub short_term: Series,
    pub integrated_lufs: f64,
    /// Highest momentary and short-term value over every 2.5 ms position.
    pub momentary_max_lufs: f64,
    pub short_term_max_lufs: f64,
    pub range: Option<Range>,
    /// Largest sample magnitude of any channel, dBFS.
    pub sample_peak_dbfs: f64,
    /// Largest 4x-oversampled magnitude of any channel, dBTP.
    pub true_peak_dbtp: f64,
}

/// Loudness of a mean square (summed over channels), LUFS.
fn loud(power: f64) -> f64 {
    if power > 0.0 {
        OFFSET + 10.0 * power.log10()
    } else {
        f64::NEG_INFINITY
    }
}

fn amp_db(a: f64) -> f64 {
    if a > 0.0 {
        20.0 * a.log10()
    } else {
        f64::NEG_INFINITY
    }
}

/// The two K-weighting stages for `rate`, each as (`b`, `a`) with `a0`
/// divided out: the high shelf first, then the high-pass.
pub fn k_weighting_coefficients(rate: u32) -> [([f64; 3], [f64; 2]); 2] {
    let fs = rate as f64;
    // The shelf's analogue prototype (corner, gain in dB, Q) and the
    // exponent that splits the gain between its zero and pole.
    let (f0, gain_db, q) = (1681.974450955533, 3.999843853973347, 0.7071752369554196);
    let k = (std::f64::consts::PI * f0 / fs).tan();
    let vh = 10f64.powf(gain_db / 20.0);
    let vb = vh.powf(0.4996667741545416);
    let a0 = 1.0 + k / q + k * k;
    let shelf = (
        [
            (vh + vb * k / q + k * k) / a0,
            2.0 * (k * k - vh) / a0,
            (vh - vb * k / q + k * k) / a0,
        ],
        [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
    );
    let (f0, q) = (38.13547087602444, 0.5003270373238773);
    let k = (std::f64::consts::PI * f0 / fs).tan();
    let a0 = 1.0 + k / q + k * k;
    let high_pass = (
        [1.0, -2.0, 1.0],
        [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
    );
    [shelf, high_pass]
}

/// The K-weighting filter pair for `rate`, ready to run (shelf first).
pub fn k_weighting(rate: u32) -> [Biquad; 2] {
    let [(sb, sa), (hb, ha)] = k_weighting_coefficients(rate);
    [
        Biquad::from_coefficients(sb, sa),
        Biquad::from_coefficients(hb, ha),
    ]
}

/// The interpolation filter of BS.1770 Annex 2: four phases of twelve
/// taps. Point `p` of frame `n` is `sum_k PHASES[p][k] x[n + 6 - k]`, at
/// `n + 0.125 + p / 4`. Exact binary fractions.
const PHASES: [[f64; 12]; 4] = [
    [
        0.001708984375,
        0.010986328125,
        -0.0196533203125,
        0.033203125,
        -0.0594482421875,
        0.1373291015625,
        0.97216796875,
        -0.102294921875,
        0.047607421875,
        -0.026611328125,
        0.014892578125,
        -0.00830078125,
    ],
    [
        -0.0291748046875,
        0.029296875,
        -0.0517578125,
        0.089111328125,
        -0.16650390625,
        0.465087890625,
        0.77978515625,
        -0.2003173828125,
        0.1015625,
        -0.0582275390625,
        0.0330810546875,
        -0.0189208984375,
    ],
    [
        -0.0189208984375,
        0.0330810546875,
        -0.0582275390625,
        0.1015625,
        -0.2003173828125,
        0.77978515625,
        0.465087890625,
        -0.16650390625,
        0.089111328125,
        -0.0517578125,
        0.029296875,
        -0.0291748046875,
    ],
    [
        -0.00830078125,
        0.014892578125,
        -0.026611328125,
        0.047607421875,
        -0.102294921875,
        0.97216796875,
        0.1373291015625,
        -0.0594482421875,
        0.033203125,
        -0.0196533203125,
        0.010986328125,
        0.001708984375,
    ],
];

/// Running maximum of the 4x-oversampled points of one channel.
struct TruePeak {
    /// The last 12 input samples, newest first.
    history: [f64; 12],
    pushed: usize,
    peak: f64,
}

impl TruePeak {
    fn new() -> Self {
        TruePeak {
            history: [0.0; 12],
            pushed: 0,
            peak: 0.0,
        }
    }

    fn push(&mut self, x: f64) {
        self.history.copy_within(0..11, 1);
        self.history[0] = x;
        self.pushed += 1;
        // Once six samples have gone in, the filter's centre is at frame
        // `pushed - 7`: the first output belongs to frame 0.
        if self.pushed > 6 {
            for phase in &PHASES {
                let v: f64 = phase.iter().zip(&self.history).map(|(c, h)| c * h).sum();
                self.peak = self.peak.max(v.abs());
            }
        }
    }

    /// Feed the six zeros that bring the last frames to the filter's
    /// centre.
    fn finish(&mut self) -> f64 {
        for _ in 0..6 {
            self.push(0.0);
        }
        self.peak
    }
}

/// Largest magnitude of `x`.
pub fn sample_peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0f32, |m, v| m.max(v.abs()))
}

/// True peak of one channel, linear: the largest of the sample peak and
/// the 4x-oversampled points (see the module header).
pub fn true_peak(x: &[f32]) -> f64 {
    let mut tp = TruePeak::new();
    for &v in x {
        tp.push(v as f64);
    }
    tp.finish().max(sample_peak(x) as f64)
}

/// Measure planar channels (one or two slices; the shortest sets the
/// length). `None` for another channel count, a rate under 400 Hz or an
/// empty buffer.
pub fn measure(channels: &[&[f32]], rate: u32, settings: &Settings) -> Option<Report> {
    let frames = channels.iter().map(|c| c.len()).min()?;
    run(channels.len(), frames, rate, settings, |c, n| {
        channels[c][n]
    })
}

/// Measure interleaved samples of `channels` (1 or 2) channels; a last
/// incomplete frame is ignored. `None` as [`measure`].
pub fn measure_interleaved(
    samples: &[f32],
    channels: usize,
    rate: u32,
    settings: &Settings,
) -> Option<Report> {
    if channels == 0 {
        return None;
    }
    run(
        channels,
        samples.len() / channels,
        rate,
        settings,
        |c, n| samples[n * channels + c],
    )
}

/// End (exclusive) of step `i`, frames.
fn edge(i: usize, rate: u32) -> usize {
    (i as u64 * rate as u64 / STEPS_PER_S) as usize
}

fn run(
    nch: usize,
    frames: usize,
    rate: u32,
    settings: &Settings,
    get: impl Fn(usize, usize) -> f32,
) -> Option<Report> {
    if !(1..=2).contains(&nch) || frames == 0 || rate < STEPS_PER_S as u32 {
        return None;
    }
    let weight = if nch == 1 && settings.mono == Mono::Dual {
        2.0
    } else {
        1.0
    };
    let nsteps = (frames as u64 * STEPS_PER_S / rate as u64) as usize;
    let mut filters: Vec<[Biquad; 2]> = (0..nch).map(|_| k_weighting(rate)).collect();
    let mut peaks: Vec<TruePeak> = (0..nch).map(|_| TruePeak::new()).collect();
    let mut sample_pk = 0.0f64;
    // Sum of the weighted K-weighted power of each step.
    let mut steps: Vec<f64> = Vec::with_capacity(nsteps);
    let mut acc = 0.0f64;
    let mut next_edge = edge(1, rate);
    for n in 0..frames {
        for (c, f) in filters.iter_mut().enumerate() {
            let x = get(c, n) as f64;
            sample_pk = sample_pk.max(x.abs());
            peaks[c].push(x);
            let shelved = f[0].run(x);
            let y = f[1].run(shelved);
            acc += weight * y * y;
        }
        if n + 1 == next_edge && steps.len() < nsteps {
            steps.push(acc);
            acc = 0.0;
            next_edge = edge(steps.len() + 1, rate);
        }
    }
    let true_pk = peaks
        .iter_mut()
        .map(TruePeak::finish)
        .fold(sample_pk, f64::max);

    // Prefix sums over steps: a window is a difference.
    let mut prefix = Vec::with_capacity(steps.len() + 1);
    prefix.push(0.0f64);
    for s in &steps {
        prefix.push(prefix.last().unwrap() + s);
    }
    // Mean power of the `len` steps ending at step `end`.
    let window = |end: usize, len: usize| -> f64 {
        (prefix[end] - prefix[end - len]) / (edge(end, rate) - edge(end - len, rate)) as f64
    };

    // Gating blocks: 400 ms every 100 ms.
    let blocks: Vec<f64> = (MOMENTARY_STEPS..=nsteps)
        .step_by(BLOCK_HOP)
        .map(|end| window(end, MOMENTARY_STEPS))
        .collect();
    let integrated_lufs = gated_mean(&blocks, RELATIVE_GATE_LU);

    let stride = ((settings.hop_s * STEPS_PER_S as f64).round().max(1.0)) as usize;
    let series = |len: usize| -> Series {
        let values = (len..=nsteps)
            .step_by(stride)
            .map(|end| loud(window(end, len)))
            .collect();
        Series {
            first_s: len as f64 / STEPS_PER_S as f64,
            hop_s: stride as f64 / STEPS_PER_S as f64,
            values,
        }
    };
    let max_of = |len: usize| -> f64 {
        (len..=nsteps)
            .map(|end| loud(window(end, len)))
            .fold(f64::NEG_INFINITY, f64::max)
    };

    // Loudness range from the short-term values every 100 ms.
    let short_power: Vec<f64> = (SHORT_STEPS..=nsteps)
        .step_by(BLOCK_HOP)
        .map(|end| window(end, SHORT_STEPS))
        .collect();
    let range = loudness_range(&short_power);

    Some(Report {
        rate,
        channels: nch,
        momentary: series(MOMENTARY_STEPS),
        short_term: series(SHORT_STEPS),
        integrated_lufs,
        momentary_max_lufs: max_of(MOMENTARY_STEPS),
        short_term_max_lufs: max_of(SHORT_STEPS),
        range,
        sample_peak_dbfs: amp_db(sample_pk),
        true_peak_dbtp: amp_db(true_pk),
    })
}

/// Loudness of the blocks (mean powers) above the absolute gate and
/// above `relative_lu` from their mean.
fn gated_mean(blocks: &[f64], relative_lu: f64) -> f64 {
    let above: Vec<f64> = blocks
        .iter()
        .copied()
        .filter(|&p| loud(p) > ABSOLUTE_GATE_LUFS)
        .collect();
    if above.is_empty() {
        return f64::NEG_INFINITY;
    }
    let threshold = loud(above.iter().sum::<f64>() / above.len() as f64) + relative_lu;
    let (sum, n) = above
        .iter()
        .filter(|&&p| loud(p) > threshold)
        .fold((0.0, 0usize), |(s, n), &p| (s + p, n + 1));
    if n == 0 {
        f64::NEG_INFINITY
    } else {
        loud(sum / n as f64)
    }
}

fn loudness_range(short_power: &[f64]) -> Option<Range> {
    let above: Vec<f64> = short_power
        .iter()
        .copied()
        .filter(|&p| loud(p) > ABSOLUTE_GATE_LUFS)
        .collect();
    if above.is_empty() {
        return None;
    }
    let threshold = loud(above.iter().sum::<f64>() / above.len() as f64) + RANGE_GATE_LU;
    let kept: Vec<f64> = above
        .iter()
        .map(|&p| loud(p))
        .filter(|&l| l > threshold)
        .collect();
    let low = percentile(&kept, 0.10)?;
    let high = percentile(&kept, 0.95)?;
    Some(Range {
        lra_lu: high - low,
        low_lufs: low,
        high_lufs: high,
    })
}

#[cfg(test)]
mod tests;
