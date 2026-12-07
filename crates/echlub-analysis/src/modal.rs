//! Modal analysis: a ringing sound as a sum of decaying sines, each mode's
//! frequency, decay rate, amplitude and phase,
//!
//! ```text
//! x(t) = sum_m A_m e^(-sigma_m t) cos(2 pi f_m t + phi_m)
//! ```
//!
//! read from the signal itself rather than from the peaks of a spectrum,
//! so the frequency is not limited by the FFT's resolution, two modes
//! closer than a spectrum can separate can both be found, and each mode's
//! damping comes out with it (decay time `T60 = 3 ln 10 / sigma`, quality
//! factor `Q = pi f / sigma`).
//!
//! How:
//! 1. Spectra of the stretch and of its opening quarter and sixteenth
//!    ([`crate::spectrum`], Hann, zero padded) give candidate peaks
//!    ([`crate::peaks`]); the short ones catch modes that die fast.
//! 2. Around each candidate the signal is mixed down to 0 Hz, low-passed
//!    (four cascaded moving averages, whose zeros fall on the frequencies
//!    that would alias) and decimated, so each band is a short complex
//!    signal of a few modes.
//! 3. A matrix pencil (Hua & Sarkar 1990) fits that band's poles: the
//!    signal subspace of its Hankel matrix (eigenvectors of `Y^H Y`), the
//!    eigenvalues of the shifted subspace pencil, then the complex
//!    amplitudes by least squares. Filtering does not move a pole, so the
//!    decay rate and frequency are those of the signal; the amplitude is
//!    corrected for the filter's gain at the mode's frequency.
//! 4. Every pole within the band, loud enough and decaying, is a mode;
//!    a mode found from two neighbouring bands is kept once.
//! 5. The same fit on three overlapping parts of the mode's life in the
//!    band signal (until it is 60 dB down: the first two thirds, the
//!    middle, the last two thirds) gives a spread
//!    of frequency and decay rate: how consistent the reading is, not a
//!    formal confidence interval. A pure decaying sine gives the same
//!    pole from any part of itself; noise, beating and a mode that is not
//!    exponential do not.
//!
//! The model is linear damping (exponential decay). A sound whose
//! partials change pitch as they decay (a hard-plucked string's tension
//! falling, say) fits less well: look at the spread and [`Mode::snr_db`].

use crate::linalg::{self, C64, ZERO};
use crate::peaks;
use crate::spectrum::{self, amp_db, Spectrum};
use crate::window::Window;

const TAU: f64 = std::f64::consts::TAU;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// Look at most at this many spectral peaks (loudest first).
    pub max_peaks: usize,
    pub min_hz: f64,
    pub max_hz: f64,
    /// A candidate peak must stand this far over the local spectrum
    /// median ([`crate::peaks::Settings::min_prominence_db`]).
    pub min_prominence_db: f64,
    /// Modes more than this under the loudest one are dropped.
    pub range_db: f64,
    /// Poles fitted in each band: the mode plus room for a neighbour or
    /// two and the noise.
    pub order: usize,
    /// Narrowest band around a candidate, Hz (each side). Wider bands keep
    /// more samples per decay: a fast decay needs a wide band.
    pub min_band_hz: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            max_peaks: 24,
            min_hz: 20.0,
            max_hz: 20_000.0,
            min_prominence_db: 15.0,
            range_db: 60.0,
            order: 6,
            min_band_hz: 25.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mode {
    pub freq_hz: f64,
    /// `sigma`, 1/s: the amplitude falls as `e^(-sigma t)`.
    pub decay_per_s: f64,
    /// Amplitude at the start of the analysed stretch (linear, full-scale
    /// sine = 1).
    pub amplitude: f64,
    /// Phase at the start of the analysed stretch, radians (cosine).
    pub phase_rad: f64,
    /// Spread (standard deviation) of the frequency over the three part
    /// fits, Hz; `None` when fewer than two parts found the mode.
    pub freq_spread_hz: Option<f64>,
    /// The same for the decay rate, 1/s.
    pub decay_spread_per_s: Option<f64>,
    /// How well the band's poles explain the band signal: model power over
    /// residual power, dB.
    pub snr_db: f64,
}

impl Mode {
    /// Time to fall 60 dB, seconds (infinite for a mode that does not
    /// decay).
    pub fn t60_s(&self) -> f64 {
        if self.decay_per_s > 0.0 {
            3.0 * std::f64::consts::LN_10 / self.decay_per_s
        } else {
            f64::INFINITY
        }
    }

    /// Quality factor `pi f / sigma` (infinite for no decay).
    pub fn q(&self) -> f64 {
        if self.decay_per_s > 0.0 {
            std::f64::consts::PI * self.freq_hz / self.decay_per_s
        } else {
            f64::INFINITY
        }
    }

    pub fn level_db(&self) -> f64 {
        amp_db(self.amplitude)
    }
}

/// The modes of `x` (one ringing stretch, best started just after the
/// attack), ascending in frequency.
pub fn analyse(x: &[f32], sample_rate: u32, s: &Settings) -> Vec<Mode> {
    let sr = sample_rate as f64;
    // Candidates from the whole stretch (fine resolution, slow modes) and
    // from its opening quarter and sixteenth (a fast decay is gone by the
    // end and averages away in the long spectrum). A short spectrum's peak
    // joins only away from the candidates already there.
    let spec_of = |len: usize| {
        Spectrum::of(
            &x[..len.min(x.len())],
            sample_rate,
            &spectrum::Settings {
                window: Window::Hann,
                zero_pad: 4,
            },
        )
    };
    let Some(spec) = spec_of(x.len()) else {
        return Vec::new();
    };
    let peak_settings = peaks::Settings {
        max_peaks: s.max_peaks,
        min_prominence_db: s.min_prominence_db,
        range_db: s.range_db,
        min_hz: s.min_hz,
        max_hz: s.max_hz.min(sr / 2.0),
        ..peaks::Settings::default()
    };
    let mut cands: Vec<f64> = peaks::find(&spec, &peak_settings)
        .into_iter()
        .map(|p| p.freq_hz)
        .collect();
    for part in [4, 16] {
        let len = x.len() / part;
        if len < 2048 {
            break;
        }
        let Some(short) = spec_of(len) else { break };
        for p in peaks::find(&short, &peak_settings) {
            if cands
                .iter()
                .all(|&c| (c - p.freq_hz).abs() > 2.0 * short.frame_bin_hz)
            {
                cands.push(p.freq_hz);
            }
        }
    }
    cands.sort_by(f64::total_cmp);

    let mut found: Vec<(Mode, f64)> = Vec::new(); // mode, its band's centre
    for (i, &fc) in cands.iter().enumerate() {
        let gap = [
            i.checked_sub(1).map(|j| fc - cands[j]),
            cands.get(i + 1).map(|g| g - fc),
        ]
        .into_iter()
        .flatten()
        .fold(f64::INFINITY, f64::min);
        let bw = (0.5 * gap)
            .max(s.min_band_hz)
            .max(4.0 * spec.frame_bin_hz)
            .min(0.5 * fc)
            .min(sr / 8.0);
        let Some(band) = Band::new(x, sr, fc, bw) else {
            continue;
        };
        // Everything the band's signal still holds unaliased (within the
        // decimated rate's +-4 bw): the other candidates and the negative-
        // frequency images of all of them, plus two poles for the rest.
        let seen = 4.0 * bw;
        let inside = cands.iter().filter(|&&c| (c - fc).abs() <= seen).count()
            + cands.iter().filter(|&&c| c + fc <= seen).count();
        let order = s.order.max(inside + 2).min(MAX_ORDER);
        for m in band.modes(order) {
            found.push((m, fc));
        }
    }
    // Loud enough, and one copy of a mode two bands both saw (keep the one
    // whose band was centred nearer it).
    let loudest = found.iter().map(|(m, _)| m.amplitude).fold(0.0, f64::max);
    let floor = loudest * 10f64.powf(-s.range_db / 20.0);
    found.retain(|(m, _)| m.amplitude >= floor && m.freq_hz >= s.min_hz && m.freq_hz <= s.max_hz);
    found.sort_by(|a, b| a.0.freq_hz.total_cmp(&b.0.freq_hz));
    let same = 0.5 * spec.frame_bin_hz;
    let mut out: Vec<(Mode, f64)> = Vec::new();
    for (m, fc) in found {
        match out.last_mut() {
            Some((prev, pfc)) if (m.freq_hz - prev.freq_hz).abs() < same => {
                if (m.freq_hz - fc).abs() < (prev.freq_hz - *pfc).abs() {
                    *prev = m;
                    *pfc = fc;
                }
            }
            _ => out.push((m, fc)),
        }
    }
    out.into_iter().map(|(m, _)| m).collect()
}

/// One candidate's band: the signal mixed down by `fc`, low-passed and
/// decimated.
struct Band {
    /// Decimated complex samples.
    y: Vec<C64>,
    fc: f64,
    bw: f64,
    /// Decimation factor (the moving-average length).
    d: usize,
    sr: f64,
    /// Time of `y[0]` in the stretch, seconds.
    t0: f64,
}

/// Fewest decimated samples a band is fitted on.
const MIN_BAND_SAMPLES: usize = 24;
/// Most columns of the Hankel matrix (the pencil parameter plus one).
const MAX_PENCIL: usize = 64;
/// Per part fit, its poles as (frequency offset Hz, decay rate 1/s).
type PartPoles = Vec<Vec<(f64, f64)>>;

/// Most poles fitted in one band.
const MAX_ORDER: usize = 20;

impl Band {
    fn new(x: &[f32], sr: f64, fc: f64, bw: f64) -> Option<Band> {
        // Decimated rate about 8 x the half-band: the filter's zeros (at
        // multiples of sr / d) land on what would alias onto 0 Hz.
        let mut d = ((sr / (8.0 * bw)).floor() as usize).max(1);
        while d > 1 && (x.len().saturating_sub(4 * d)) / d < MIN_BAND_SAMPLES {
            d /= 2;
        }
        let n = x.len();
        let h = 2 * (d - 1); // half the cascade's support
        if n <= 2 * h + MIN_BAND_SAMPLES {
            return None;
        }
        // Mix down: x[i] e^{-i 2 pi fc i / sr}. The phase is wrapped
        // through an integer cycle count so long stretches stay exact.
        let step = fc / sr;
        let mut u: Vec<C64> = (0..n)
            .map(|i| {
                let cyc = (i as f64 * step).fract();
                C64::from_polar(x[i] as f64, -TAU * cyc)
            })
            .collect();
        // Four causal moving averages of length d.
        for _ in 0..4 {
            let mut acc = ZERO;
            let mut out = vec![ZERO; n];
            for i in 0..n {
                acc += u[i];
                if i >= d {
                    acc -= u[i - d];
                }
                out[i] = acc.scale(1.0 / d as f64);
            }
            u = out;
        }
        // Causal output at i is centred on i - h: keep centres h.. that
        // have their whole support inside the stretch, every d-th.
        let mut y = Vec::new();
        let mut c = h;
        while c + h < n {
            y.push(u[c + h]);
            c += d;
        }
        if y.len() < MIN_BAND_SAMPLES {
            return None;
        }
        Some(Band {
            y,
            fc,
            bw,
            d,
            sr,
            t0: h as f64 / sr,
        })
    }

    /// The centred cascade's response to `e^(s t)` (`s` complex, 1/s):
    /// the output is `response(s) e^(s t)`. For a decaying mode this, not
    /// the gain at its frequency alone, is what scales and turns it.
    fn response(&self, s: C64) -> C64 {
        let mid = (self.d as f64 - 1.0) / 2.0;
        let mut acc = ZERO;
        for k in 0..self.d {
            acc += s.scale(-(k as f64 - mid) / self.sr).exp();
        }
        let g = acc.scale(1.0 / self.d as f64);
        g * g * g * g
    }

    fn modes(&self, order: usize) -> Vec<Mode> {
        let fs = self.sr / self.d as f64;
        let Some(full) = pencil(&self.y, order) else {
            return Vec::new();
        };
        let n = self.y.len();
        // Part fits over the first `len` samples, cached by `len`.
        let mut part_cache: Vec<(usize, PartPoles)> = Vec::new();
        let mut parts_of = |len: usize| -> PartPoles {
            if let Some((_, p)) = part_cache.iter().find(|(l, _)| *l == len) {
                return p.clone();
            }
            let p: Vec<Vec<(f64, f64)>> =
                [(0, 2 * len / 3), (len / 6, 5 * len / 6), (len / 3, len)]
                    .into_iter()
                    .filter_map(|(a, b)| pencil(&self.y[a..b], order))
                    .map(|f| f.poles.iter().map(|&z| pole_freq_decay(z, fs)).collect())
                    .collect();
            part_cache.push((len, p.clone()));
            p
        };
        let fd = |z: &C64| pole_freq_decay(*z, fs).0;
        let biggest = full
            .poles
            .iter()
            .zip(&full.amps)
            .filter(|(z, _)| fd(z).abs() <= self.bw)
            .map(|(_, c)| c.abs())
            .fold(0.0, f64::max);
        let mut out = Vec::new();
        for (&z, &c) in full.poles.iter().zip(&full.amps) {
            let (df, sigma) = pole_freq_decay(z, fs);
            // In the band, decaying (or nearly steady), not a noise pole
            // that dies within a couple of samples, and not a sliver beside
            // the band's loudest mode.
            if df.abs() > self.bw || sigma < -0.05 * fs / n as f64 || sigma > 0.5 * fs {
                continue;
            }
            if c.abs() < 0.05 * biggest {
                continue;
            }
            // y(t0) = c = (A/2) e^{i phi} e^{s t0} H(s), s = -sigma + i 2 pi df.
            let s_c = C64::new(-sigma, TAU * df);
            let h = self.response(s_c);
            if h.abs() < 0.05 {
                continue;
            }
            let start = c / (h * s_c.scale(self.t0).exp());
            let freq = self.fc + df;
            let amplitude = 2.0 * start.abs();
            let phase = start.arg();
            // The parts cover the mode's own life (60 dB down, or the whole
            // band signal), rounded to an eighth of the band signal so
            // modes of similar decay share the fits.
            let life = if sigma > 0.0 {
                (3.0 * std::f64::consts::LN_10 / sigma * fs) as usize
            } else {
                n
            };
            let eighth = (n / 8).max(1);
            let len = (life.div_ceil(eighth) * eighth).clamp((2 * MIN_BAND_SAMPLES).min(n), n);
            let parts = parts_of(len);
            let matched: Vec<(f64, f64)> = parts
                .iter()
                .filter_map(|ps| {
                    ps.iter()
                        .copied()
                        .min_by(|a, b| (a.0 - df).abs().total_cmp(&(b.0 - df).abs()))
                        .filter(|p| (p.0 - df).abs() < 0.25 * self.bw)
                })
                .collect();
            let spread = |f: fn(&(f64, f64)) -> f64| {
                (matched.len() >= 2).then(|| {
                    let v: Vec<f64> = matched.iter().map(f).collect();
                    let mean = v.iter().sum::<f64>() / v.len() as f64;
                    (v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (v.len() - 1) as f64)
                        .sqrt()
                })
            };
            out.push(Mode {
                freq_hz: freq,
                decay_per_s: sigma,
                amplitude,
                phase_rad: phase,
                freq_spread_hz: spread(|p| p.0),
                decay_spread_per_s: spread(|p| p.1),
                snr_db: full.snr_db,
            });
        }
        out
    }
}

/// Frequency offset (Hz) and decay rate (1/s) of a pole `z` at rate `fs`.
fn pole_freq_decay(z: C64, fs: f64) -> (f64, f64) {
    let s = z.ln();
    (s.im * fs / TAU, -s.re * fs)
}

#[cfg(test)]
fn wrap(a: f64) -> f64 {
    let w = a.rem_euclid(TAU);
    if w > std::f64::consts::PI {
        w - TAU
    } else {
        w
    }
}

struct Fit {
    poles: Vec<C64>,
    amps: Vec<C64>,
    snr_db: f64,
}

/// Matrix-pencil fit of `y[n] = sum_k c_k z_k^n` with at most `order`
/// poles (fewer when the signal subspace is smaller).
fn pencil(y: &[C64], order: usize) -> Option<Fit> {
    let n = y.len();
    if n < MIN_BAND_SAMPLES / 2 {
        return None;
    }
    let cols = (n / 3).clamp(order + 2, MAX_PENCIL).min(n - order - 1); // L + 1
    let rows = n - cols + 1;
    if rows <= order || cols <= order + 1 {
        return None;
    }
    // R = Y^H Y, Y[i][j] = y[i + j].
    let mut r = vec![vec![ZERO; cols]; cols];
    for a in 0..cols {
        for b in a..cols {
            let mut s = ZERO;
            for i in 0..rows {
                s += y[i + a].conj() * y[i + b];
            }
            r[a][b] = s;
            r[b][a] = s.conj();
        }
    }
    let (vals, vecs) = linalg::hermitian_eigen(r);
    let top = vals.first().copied().unwrap_or(0.0);
    if top <= 0.0 {
        return None;
    }
    // Model order: the strong part of the subspace, at most `order`.
    let m = vals
        .iter()
        .take(order)
        .take_while(|&&v| v > top * 1e-7)
        .count()
        .max(1);
    // V1: rows 0..cols-1 of the top m eigenvectors, V2: rows 1..cols.
    let v1: Vec<Vec<C64>> = (0..cols - 1)
        .map(|i| (0..m).map(|j| vecs[i][j]).collect())
        .collect();
    let v2: Vec<Vec<C64>> = (1..cols)
        .map(|i| (0..m).map(|j| vecs[i][j]).collect())
        .collect();
    let gram = |a: &Vec<Vec<C64>>, b: &Vec<Vec<C64>>| -> Vec<Vec<C64>> {
        (0..m)
            .map(|p| {
                (0..m)
                    .map(|q| {
                        let mut s = ZERO;
                        for i in 0..a.len() {
                            s += a[i][p].conj() * b[i][q];
                        }
                        s
                    })
                    .collect()
            })
            .collect()
    };
    let g = linalg::solve(gram(&v1, &v1), gram(&v1, &v2))?;
    // The eigenvectors of Y^H Y span the conjugates of the signal's pole
    // vectors (Y = sum c_k a_k b_k^T, so Y^H Y lives on conj(b_k)).
    // A pole that grows more than 120 dB over the stretch is noise the
    // subspace picked up, and its powers would swamp the least squares.
    let max_ln = (1e6f64).ln() / n as f64;
    let poles: Vec<C64> = linalg::eigenvalues(g)
        .into_iter()
        .map(C64::conj)
        .filter(|z| z.abs().ln() <= max_ln)
        .collect();
    let m = poles.len();
    if m == 0 {
        return None;
    }
    // Amplitudes: least squares over all samples.
    let mut vt_v = vec![vec![ZERO; m]; m];
    let mut vt_y = vec![vec![ZERO; 1]; m];
    let mut pw: Vec<C64> = vec![linalg::ONE; m];
    for &yi in y.iter() {
        for p in 0..m {
            for q in 0..m {
                vt_v[p][q] += pw[p].conj() * pw[q];
            }
            vt_y[p][0] += pw[p].conj() * yi;
        }
        for (w, z) in pw.iter_mut().zip(&poles) {
            *w = *w * *z;
        }
    }
    let amps: Vec<C64> = linalg::solve(vt_v, vt_y)?
        .into_iter()
        .map(|r| r[0])
        .collect();
    // Residual.
    let mut pw: Vec<C64> = vec![linalg::ONE; m];
    let (mut sig, mut res) = (0.0, 0.0);
    for &yi in y.iter() {
        let mut model = ZERO;
        for (w, c) in pw.iter().zip(&amps) {
            model += *c * *w;
        }
        sig += model.norm_sqr();
        res += (yi - model).norm_sqr();
        for (w, z) in pw.iter_mut().zip(&poles) {
            *w = *w * *z;
        }
    }
    Some(Fit {
        poles,
        amps,
        snr_db: 10.0 * (sig.max(1e-300) / res.max(1e-300)).log10(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testsignal::white_noise;

    /// `(f, sigma, amplitude, phase)` modes from t = 0, plus noise.
    fn ring(sr: u32, secs: f64, modes: &[(f64, f64, f64, f64)], noise: f64) -> Vec<f32> {
        let n = (secs * sr as f64) as usize;
        let nz = white_noise(sr, secs, noise, 5);
        (0..n)
            .map(|i| {
                let t = i as f64 / sr as f64;
                let v: f64 = modes
                    .iter()
                    .map(|&(f, s, a, p)| a * (-s * t).exp() * (TAU * f * t + p).cos())
                    .sum();
                (v + nz[i] as f64) as f32
            })
            .collect()
    }

    fn near(modes: &[Mode], f: f64) -> &Mode {
        modes
            .iter()
            .min_by(|a, b| (a.freq_hz - f).abs().total_cmp(&(b.freq_hz - f).abs()))
            .unwrap()
    }

    #[test]
    fn recovers_frequency_decay_amplitude_and_phase() {
        let sr = 48_000;
        let truth = [
            (220.0, 3.0, 0.4, 0.3),
            (587.33, 8.0, 0.2, -1.2),
            (1312.0, 20.0, 0.1, 2.0),
            (4100.5, 45.0, 0.05, 0.0),
        ];
        let x = ring(sr, 1.0, &truth, 1e-4);
        let modes = analyse(&x, sr, &Settings::default());
        assert_eq!(modes.len(), truth.len(), "{modes:#?}");
        for &(f, s, a, p) in &truth {
            let m = near(&modes, f);
            assert!((m.freq_hz - f).abs() < 0.01, "{f}: {}", m.freq_hz);
            assert!(
                (m.decay_per_s / s - 1.0).abs() < 0.02,
                "{f}: sigma {}",
                m.decay_per_s
            );
            assert!(
                (m.amplitude / a - 1.0).abs() < 0.02,
                "{f}: amplitude {}",
                m.amplitude
            );
            assert!(
                wrap(m.phase_rad - p).abs() < 0.05,
                "{f}: phase {}",
                m.phase_rad
            );
            let (fs_, ds) = (m.freq_spread_hz.unwrap(), m.decay_spread_per_s.unwrap());
            assert!(
                fs_ < 0.05 && ds < 0.05 * s,
                "{f}: spreads {fs_} Hz, {ds} /s"
            );
            assert!(m.snr_db > 30.0, "{f}: snr {}", m.snr_db);
        }
        let m = near(&modes, 220.0);
        assert!(
            (m.t60_s() - 6.9078 / 3.0).abs() < 0.05
                && (m.q() - std::f64::consts::PI * 220.0 / 3.0).abs() < 5.0
        );
    }

    #[test]
    fn separates_two_modes_closer_than_the_spectrum_resolves() {
        // 4 Hz apart in half a second: Hann's main lobe is 8 Hz wide.
        let sr = 48_000;
        let truth = [(1000.0, 2.0, 0.3, 0.0), (1004.0, 3.0, 0.2, 1.0)];
        let x = ring(sr, 0.5, &truth, 1e-5);
        let modes = analyse(&x, sr, &Settings::default());
        assert_eq!(modes.len(), 2, "{modes:#?}");
        for (&(f, s, a, _), m) in truth.iter().zip(&modes) {
            assert!((m.freq_hz - f).abs() < 0.05, "{f}: {}", m.freq_hz);
            assert!(
                (m.decay_per_s - s).abs() < 0.3,
                "{f}: sigma {}",
                m.decay_per_s
            );
            assert!(
                (m.amplitude / a - 1.0).abs() < 0.05,
                "{f}: amplitude {}",
                m.amplitude
            );
        }
    }

    #[test]
    fn noise_alone_has_no_modes_and_short_input_is_empty() {
        let sr = 48_000;
        let x = white_noise(sr, 1.0, 0.1, 21);
        assert!(analyse(&x, sr, &Settings::default()).is_empty());
        assert!(analyse(&[0.0; 4], sr, &Settings::default()).is_empty());
    }
}
