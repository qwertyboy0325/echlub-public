//! Hits in a recording: sudden level rises that stand clear of the noise
//! floor, each with a short description of its sound (band energy shares,
//! spectral centroid, zero-crossing rate, decay time, number of bursts).
//!
//! Moved out of `echlub-voice`'s percussion module, which names the hits
//! as drums on top of this. The defaults were set on synthesised mouth and
//! hand sounds (see that module); they are hypotheses for any other source.
//! Not for an audio callback (allocates).

use std::f64::consts::TAU;

use crate::filter::Biquad;
use crate::pitch::{track, YinConfig};
use crate::stats::percentile;

/// Number of features in [`HitFeatures::vector`].
pub const FEATURE_COUNT: usize = 6;

/// Energy under this counts as "low" (kick body, table thump). Phone
/// microphones roll off under ~100-150 Hz, so the band is kept wide.
pub const LOW_BAND_HZ: f64 = 300.0;
/// Energy over this counts as "high" ("ts").
pub const HIGH_BAND_HZ: f64 = 5000.0;

/// What one hit sounds like. The spectrum is the first ~43 ms after the
/// onset with the take's background noise spectrum subtracted.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct HitFeatures {
    /// Share of the energy under [`LOW_BAND_HZ`], 0..=1.
    pub low_ratio: f64,
    /// Share of the energy over [`HIGH_BAND_HZ`], 0..=1.
    pub high_ratio: f64,
    /// Magnitude-weighted spectral centroid.
    pub centroid_hz: f64,
    /// Zero crossings per second over the first 30 ms.
    pub zero_crossing_hz: f64,
    /// Onset until the level is 15 dB under its peak (or reaches the
    /// noise floor, or the next rise).
    pub duration_ms: f64,
    /// Separate bursts over 1 kHz in the first 60 ms (a clap made of
    /// several close slaps counts 2 or more).
    pub bursts: f64,
}

impl HitFeatures {
    /// Feature vector on comparable scales (ratios as is, logs of
    /// frequencies and of the duration, bursts capped at 4).
    pub fn vector(&self) -> [f64; FEATURE_COUNT] {
        [
            self.low_ratio,
            self.high_ratio,
            self.centroid_hz.max(20.0).ln(),
            self.zero_crossing_hz.max(20.0).ln(),
            self.duration_ms.max(5.0).ln(),
            self.bursts.min(4.0),
        ]
    }
}

/// One detected hit, not yet named.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Hit {
    pub time_s: f64,
    /// Peak short-term (1 ms) RMS amplitude, linear, full scale = 1.
    pub strength: f64,
    pub features: HitFeatures,
}

/// Detector settings. The defaults assume a take normalised to about
/// -20 dBFS loud-frame level.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DetectConfig {
    /// The level must rise this much within 12 ms.
    pub rise_db: f64,
    /// The hit's peak must be this far over the take's noise floor.
    pub floor_margin_db: f64,
    /// Hits more than this under the loudest level of the take are
    /// ignored.
    pub range_db: f64,
    /// Rises closer than this to the previous hit belong to it (the
    /// slaps of one clap, the click and thump of one tap).
    pub min_gap_ms: f64,
    /// A sound that lasts this long, is pitched and holds its level (see
    /// `hum_held_db`) is a hummed or sung note, not a hit.
    pub max_pitched_ms: f64,
    /// How fast a hit's own tail is taken to fall: 15 dB in this many ms.
    /// A later rise counts as a new hit only if it reaches the level the
    /// earlier sounds would still have at that moment on this slope; a
    /// softer rise is the earlier hit's breath, hiss or vowel. This is the
    /// retrigger mask of an electronic drum pad: the more energy a hit
    /// leaves, the longer it masks, and a repeat of the same strength is
    /// never masked beyond the slope (a 16th at 140 bpm, 107 ms, is masked
    /// only when it is more than ~10 dB under the one before). The slope
    /// is the 15 dB fall that ends a hit ([`HitFeatures::duration_ms`]) in
    /// 150 ms, a sound that is still "short"; 0 turns the mask off. The
    /// mask is kept for the whole signal and for the bands under and over
    /// 1 kHz, and a rise that clears it in either band by itself counts,
    /// so a soft hat after a kick is not masked by the kick's tail. Known
    /// gap: a vowel after a burst that is louder in the low band than the
    /// burst was is still read as a second hit. The slope is a hypothesis
    /// set on synthetic sounds.
    pub tail_ms: f64,
    /// A long pitched sound is a hum only if it also holds its level:
    /// between the first and the second third of the way from its peak to
    /// the end of its fall the level drops by less than this many dB. A
    /// decay that is smooth in dB (any exponential) drops 5 dB there
    /// whatever its length, a held note almost nothing (an accented
    /// attack is over by then); a voiced "boom" is loudest at its attack
    /// and falls away.
    pub hum_held_db: f64,
}

impl Default for DetectConfig {
    fn default() -> Self {
        Self {
            rise_db: 8.0,
            floor_margin_db: 10.0,
            range_db: 40.0,
            min_gap_ms: 60.0,
            max_pitched_ms: 300.0,
            tail_ms: 150.0,
            hum_held_db: 2.5,
        }
    }
}

/// Hits of a take with the default settings.
pub fn detect(x: &[f32], sample_rate: u32) -> Vec<Hit> {
    detect_with(x, sample_rate, &DetectConfig::default())
}

/// Hits of a take: sudden level rises that stand clear of the noise
/// floor, each with its features. Sustained pitched sounds are left out.
pub fn detect_with(x: &[f32], sample_rate: u32, cfg: &DetectConfig) -> Vec<Hit> {
    let sr = sample_rate as f64;
    let hop = ((sr / 1000.0).round() as usize).max(1);
    let hop_s = hop as f64 / sr;
    if sample_rate == 0 || x.len() < hop * 40 {
        return Vec::new();
    }

    // 40 Hz high-pass: DC and handling rumble are not hits.
    let mut hp = Biquad::highpass(sr, 40.0, 0.707);
    let xf: Vec<f64> = x.iter().map(|&s| hp.run(s as f64)).collect();
    let raw = hop_rms(&xf, hop);
    // Instant attack, 20 ms release: holds through the zero crossings of
    // a 60 Hz thump so its own cycles are not read as new rises.
    let release = (-hop_s / 0.020).exp();
    let env_db = envelope_db(&raw, release);
    let floor_db = percentile(&env_db, 0.2).unwrap_or(-120.0);
    let top_db = env_db.iter().copied().fold(-120.0, f64::max);
    let gate_db = (floor_db + cfg.floor_margin_db)
        .max(top_db - cfg.range_db)
        .max(-60.0);
    // The level the sounds so far would still have if they fell 15 dB in
    // `tail_ms`: the envelope, held up by its own earlier peaks. Kept for
    // the whole signal and for the bands under and over 1 kHz: a rise in a
    // band the earlier sounds left empty (a hat after a kick) is new
    // energy even when it is soft next to the whole.
    let fall_db = if cfg.tail_ms > 0.0 {
        15.0 * hop_s * 1000.0 / cfg.tail_ms
    } else {
        f64::INFINITY
    };
    let mut lp1k = Biquad::lowpass(sr, 1000.0, 0.707);
    let mut hp1k = Biquad::highpass(sr, 1000.0, 0.707);
    let low: Vec<f64> = xf.iter().map(|&s| lp1k.run(s)).collect();
    let high: Vec<f64> = xf.iter().map(|&s| hp1k.run(s)).collect();
    let raw_high = hop_rms(&high, hop);
    let bands: [(Vec<f64>, Vec<f64>); 3] = [
        (env_db.clone(), tail_level(&env_db, fall_db)),
        {
            let e = envelope_db(&hop_rms(&low, hop), release);
            let t = tail_level(&e, fall_db);
            (e, t)
        },
        {
            let e = envelope_db(&raw_high, release);
            let t = tail_level(&e, fall_db);
            (e, t)
        },
    ];

    let band_floor_db: Vec<f64> = bands
        .iter()
        .map(|(env, _)| percentile(env, 0.2).unwrap_or(-120.0))
        .collect();

    // Onsets as envelope frames.
    let back = ((0.012 / hop_s).round() as usize).max(1);
    let ahead = ((0.030 / hop_s).round() as usize).max(1);
    let mut onsets: Vec<(usize, usize)> = Vec::new(); // (onset frame, peak frame)
    let mut n = back;
    while n < env_db.len() {
        let before = env_db[n - back..n]
            .iter()
            .copied()
            .fold(f64::INFINITY, f64::min);
        if env_db[n] - before >= cfg.rise_db {
            let end = (n + ahead).min(env_db.len());
            let peak = (n..end)
                .max_by(|&a, &b| env_db[a].total_cmp(&env_db[b]))
                .unwrap_or(n);
            if env_db[peak] >= gate_db {
                // The onset is the foot of the rise: back from the peak
                // while the level stays within 15 dB of it and clear of
                // the level before and of the noise (a clap's first slap
                // can be well under its loudest; a swell of the noise
                // just before is not part of the hit).
                let foot_db = (env_db[peak] - 15.0)
                    .max(before + 4.0)
                    .max(floor_db + 8.0)
                    .min(env_db[peak] - 3.0);
                let mut onset = peak;
                while onset > n - back && env_db[onset - 1] >= foot_db {
                    onset -= 1;
                }
                let far_enough = onsets.last().is_none_or(|&(last, _)| {
                    (onset as f64 - last as f64) * hop_s * 1000.0 >= cfg.min_gap_ms
                });
                // A new hit has to stand above what is left of the
                // earlier ones, not only above the last 12 ms. Its level
                // is its loudest point in the first 60 ms (the span of a
                // clap's slaps, the first of which can be the softest).
                // The whole signal decides; the low and the high band
                // also count when they rise by `rise_db` themselves.
                let reach_end = (n + (0.060 / hop_s) as usize).min(env_db.len());
                let above_tail = bands.iter().enumerate().any(|(b, (env, tail))| {
                    let reach = env[n..reach_end].iter().copied().fold(f64::MIN, f64::max);
                    let reach = if b == 0 { reach.max(env[peak]) } else { reach };
                    let own_rise = env[n - back..n]
                        .iter()
                        .copied()
                        .fold(f64::INFINITY, f64::min);
                    reach >= tail[onset.saturating_sub(1)]
                        && (b == 0
                            || (reach - own_rise >= cfg.rise_db
                                && reach >= band_floor_db[b] + cfg.floor_margin_db))
                });
                if far_enough && above_tail {
                    onsets.push((onset, peak));
                }
                n = peak + 1;
                continue;
            }
        }
        n += 1;
    }
    if onsets.is_empty() {
        return Vec::new();
    }

    let spectrum = SpectrumAnalyser::new(&xf, sr);

    let mut hits = Vec::with_capacity(onsets.len());
    for (k, &(onset, peak)) in onsets.iter().enumerate() {
        let next = onsets.get(k + 1).map_or(env_db.len(), |&(o, _)| o);
        let stop_db = (env_db[peak] - 15.0).max(floor_db + 3.0);
        let limit = next.min(peak + (1.0 / hop_s) as usize).min(env_db.len());
        let end = (peak..limit)
            .find(|&i| env_db[i] < stop_db)
            .unwrap_or(limit);
        let duration_ms = (end - onset) as f64 * hop_s * 1000.0;

        let third = (end - peak) / 3;
        let holds_level =
            third == 0 || env_db[peak + third] - env_db[peak + 2 * third] < cfg.hum_held_db;
        if duration_ms >= cfg.max_pitched_ms && holds_level {
            let from = ((onset * hop) + (0.05 * sr) as usize).min(x.len());
            let to = (end * hop).min(x.len());
            if is_pitched(&x[from..to], sample_rate) {
                continue;
            }
        }

        let start = onset * hop;
        let (low_ratio, high_ratio, centroid_hz) = spectrum.features(start);
        let zc_end = (start + (0.030 * sr) as usize).min(xf.len());
        let zero_crossing_hz = if zc_end > start + 1 {
            let crossings = xf[start..zc_end]
                .windows(2)
                .filter(|w| (w[0] >= 0.0) != (w[1] >= 0.0))
                .count();
            crossings as f64 * sr / (zc_end - start) as f64
        } else {
            0.0
        };
        let burst_end = (onset + (0.060 / hop_s) as usize).min(raw_high.len());
        let bursts = count_bursts(&raw_high[onset.min(burst_end)..burst_end]);

        hits.push(Hit {
            time_s: onset as f64 * hop_s,
            strength: 10f64.powf(env_db[peak] / 20.0),
            features: HitFeatures {
                low_ratio,
                high_ratio,
                centroid_hz,
                zero_crossing_hz,
                duration_ms,
                bursts,
            },
        });
    }
    hits
}

/// Level in dB of an RMS trace with instant attack and a release factor
/// per frame.
fn envelope_db(raw: &[f64], release: f64) -> Vec<f64> {
    let mut held = 0.0f64;
    raw.iter()
        .map(|&r| {
            held = r.max(held * release);
            20.0 * held.max(1e-6).log10()
        })
        .collect()
}

/// The level of `env_db` held up by its own earlier peaks, which fall
/// `fall_db` per frame.
fn tail_level(env_db: &[f64], fall_db: f64) -> Vec<f64> {
    let mut held = env_db.first().copied().unwrap_or(-120.0);
    env_db
        .iter()
        .map(|&e| {
            held = e.max(held - fall_db);
            held
        })
        .collect()
}

/// RMS of consecutive `hop`-sample blocks.
fn hop_rms(x: &[f64], hop: usize) -> Vec<f64> {
    x.chunks_exact(hop)
        .map(|c| (c.iter().map(|v| v * v).sum::<f64>() / hop as f64).sqrt())
        .collect()
}

/// At least half of the clip's frames have a pitch (the crate's YIN with
/// its voice settings).
fn is_pitched(clip: &[f32], sample_rate: u32) -> bool {
    let cfg = YinConfig::voice(sample_rate);
    let frames = track(clip, cfg, (cfg.window / 2).max(1), -200.0);
    if frames.is_empty() {
        return false;
    }
    let voiced = frames.iter().filter(|f| f.pitch.is_some()).count();
    voiced * 2 >= frames.len()
}

/// Separate bursts in a 1 ms RMS trace: peaks within 10 dB of the loudest
/// with a dip of at least 6 dB between them (3 ms power smoothing, so a
/// steady noise burst counts once).
fn count_bursts(raw: &[f64]) -> f64 {
    if raw.is_empty() {
        return 0.0;
    }
    let smooth: Vec<f64> = (0..raw.len())
        .map(|i| {
            let lo = i.saturating_sub(1);
            let hi = (i + 2).min(raw.len());
            (raw[lo..hi].iter().map(|v| v * v).sum::<f64>() / (hi - lo) as f64).sqrt()
        })
        .collect();
    let top = smooth.iter().copied().fold(0.0, f64::max);
    if top <= 0.0 {
        return 0.0;
    }
    let mut count = 0usize;
    let mut last_peak = 0.0f64;
    let mut dip = f64::INFINITY;
    for i in 0..smooth.len() {
        let v = smooth[i];
        let left = if i == 0 { 0.0 } else { smooth[i - 1] };
        let right = smooth.get(i + 1).copied().unwrap_or(0.0);
        dip = dip.min(v);
        if v >= left && v >= right && v >= 0.316 * top {
            if count == 0 || dip <= 0.5 * v.min(last_peak) {
                count += 1;
                last_peak = v;
                dip = v;
            } else if v > last_peak {
                last_peak = v;
            }
        }
    }
    count as f64
}

/// Spectra of ~43 ms windows of one take, with the take's background
/// noise spectrum (from its quietest windows) for subtraction.
struct SpectrumAnalyser<'a> {
    x: &'a [f64],
    sr: f64,
    n: usize,
    window: Vec<f64>,
    noise: Vec<f64>,
}

impl<'a> SpectrumAnalyser<'a> {
    fn new(x: &'a [f64], sr: f64) -> Self {
        let n = 1usize << ((sr * 0.043).max(64.0).log2().round() as u32);
        let fade_in = ((sr * 0.002) as usize).clamp(1, n / 4);
        // Short fade in, flat first half, cosine fade out: the attack
        // counts in full.
        let window: Vec<f64> = (0..n)
            .map(|i| {
                if i < fade_in {
                    0.5 - 0.5 * (TAU * 0.5 * i as f64 / fade_in as f64).cos()
                } else if i < n / 2 {
                    1.0
                } else {
                    0.5 + 0.5 * (TAU * 0.5 * (i - n / 2) as f64 / (n / 2) as f64).cos()
                }
            })
            .collect();
        let mut this = Self {
            x,
            sr,
            n,
            window,
            noise: vec![0.0; n / 2],
        };
        this.noise = this.noise_spectrum();
        this
    }

    fn power(&self, start: usize) -> Vec<f64> {
        let mut re = vec![0.0; self.n];
        let mut im = vec![0.0; self.n];
        for (i, slot) in re.iter_mut().enumerate() {
            if let Some(v) = self.x.get(start + i) {
                *slot = v * self.window[i];
            }
        }
        fft(&mut re, &mut im);
        (0..self.n / 2)
            .map(|k| re[k] * re[k] + im[k] * im[k])
            .collect()
    }

    /// Mean power spectrum of the quietest fifth of the take's windows
    /// (at most 8), using only windows 20 dB under the loudest one; zero
    /// when there is none (a take without pauses).
    fn noise_spectrum(&self) -> Vec<f64> {
        let mut energies: Vec<(f64, usize)> = self
            .x
            .chunks_exact(self.n)
            .enumerate()
            .map(|(i, c)| (c.iter().map(|v| v * v).sum::<f64>(), i * self.n))
            .collect();
        let mut noise = vec![0.0; self.n / 2];
        let loudest = energies.iter().map(|e| e.0).fold(0.0, f64::max);
        energies.sort_by(|a, b| a.0.total_cmp(&b.0));
        let take = (energies.len() / 5).clamp(1, 8).min(energies.len());
        let quiet: Vec<usize> = energies[..take]
            .iter()
            .filter(|e| e.0 <= loudest * 0.01)
            .map(|e| e.1)
            .collect();
        for &start in &quiet {
            for (slot, p) in noise.iter_mut().zip(self.power(start)) {
                *slot += p / quiet.len() as f64;
            }
        }
        noise
    }

    /// (low ratio, high ratio, centroid Hz) of the window that starts
    /// 2 ms before `onset`.
    fn features(&self, onset: usize) -> (f64, f64, f64) {
        let start = onset.saturating_sub((self.sr * 0.002) as usize);
        let power = self.power(start);
        let measure = |subtract: f64| {
            let (mut total, mut low, mut high, mut num, mut den) = (0.0, 0.0, 0.0, 0.0, 0.0);
            for (k, &p) in power.iter().enumerate() {
                let f = k as f64 * self.sr / self.n as f64;
                if !(40.0..=16_000.0).contains(&f) {
                    continue;
                }
                let p = (p - subtract * self.noise[k]).max(0.0);
                total += p;
                if f < LOW_BAND_HZ {
                    low += p;
                }
                if f > HIGH_BAND_HZ {
                    high += p;
                }
                num += p.sqrt() * f;
                den += p.sqrt();
            }
            (total, low, high, num, den)
        };
        // Twice the mean noise power: the noise left in a bin after
        // subtraction is then small next to the hit.
        let mut m = measure(2.0);
        if m.0 <= 1e-18 {
            m = measure(0.0);
        }
        let (total, low, high, num, den) = m;
        if total <= 0.0 || den <= 0.0 {
            return (0.0, 0.0, 0.0);
        }
        (low / total, high / total, num / den)
    }
}

/// In-place radix-2 FFT; `re.len()` is a power of two.
fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let angle = -TAU / len as f64;
        let (w_re, w_im) = (angle.cos(), angle.sin());
        for start in (0..n).step_by(len) {
            let (mut c, mut s) = (1.0, 0.0);
            for k in 0..len / 2 {
                let (a, b) = (start + k, start + k + len / 2);
                let (t_re, t_im) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                re[b] = re[a] - t_re;
                im[b] = im[a] - t_im;
                re[a] += t_re;
                im[a] += t_im;
                let next = c * w_re - s * w_im;
                s = c * w_im + s * w_re;
                c = next;
            }
        }
        len <<= 1;
    }
}
