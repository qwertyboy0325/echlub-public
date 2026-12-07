//! Onsets of a source, and how long each hit's low body lasts.

/// The onsets of a stereo source (frames), at `rate`:
///
/// - the energy of the mid's first difference (high frequencies weighted
///   up, about 6 dB per octave: a hit over a sustained tone stands out)
///   in blocks of 2 ms;
/// - a block 9 dB above the mean of the 20 ms before it and above -45 dB
///   of the loudest block starts a hit; at most one per 30 ms;
/// - the onset is the first frame of that block whose mid reaches a
///   fifth of the block's peak.
///
/// Soft attacks (a rise spread over more than about 20 ms) are not found,
/// nor a low thump with no click over louder high content: they are
/// stretched with everything else.
pub fn onsets(l: &[f32], r: &[f32], rate: u32) -> Vec<u64> {
    let n = l.len().min(r.len());
    let b = ((0.002 * rate as f64).round() as usize).max(1);
    let mid = |i: usize| l[i] as f64 + r[i] as f64;
    let blocks = n / b;
    let mut e = Vec::with_capacity(blocks);
    for k in 0..blocks {
        let mut acc = 0.0;
        for i in k * b..(k + 1) * b {
            let d = mid(i) - if i > 0 { mid(i - 1) } else { 0.0 };
            acc += d * d;
        }
        e.push(acc / b as f64);
    }
    let peak = e.iter().cloned().fold(0.0, f64::max);
    let gap = 0.030 * rate as f64;
    let mut out: Vec<u64> = Vec::new();
    for k in 10..blocks {
        let before = e[k - 10..k].iter().sum::<f64>() / 10.0;
        if e[k] > before * 7.943 && e[k] > peak * 3.162e-5 && out.last().is_none_or(|&o| (k * b) as f64 - o as f64 > gap) {
            let m = (k * b..(k + 1) * b).map(|i| mid(i).abs()).fold(0.0, f64::max);
            let first = (k * b..(k + 1) * b).find(|&i| mid(i).abs() >= 0.2 * m).unwrap_or(k * b);
            out.push(first as u64);
        }
    }
    out
}

/// How long each onset's low body lasts (frames from the onset): the mid
/// low-passed (two moving averages of 1/150 s: nulls at 150 Hz and its
/// multiples), its envelope (peak |x| in 5 ms blocks); the time from the
/// onset until the envelope, after its peak in the first 60 ms, falls 20
/// dB below that peak or back to within 6 dB of its level in the 20 ms
/// before the hit (a kick over a held bass), whichever comes first. At
/// least 40 ms, at most 200 ms (a kick's body; a hit with no low end gets
/// 40 ms).
pub fn bodies(l: &[f32], r: &[f32], rate: u32, onsets: &[u64]) -> Vec<u64> {
    let n = l.len().min(r.len());
    let rate = rate as f64;
    let (min, max) = ((0.040 * rate) as u64, (0.200 * rate) as u64);
    let avg = ((rate / 150.0).round() as usize).max(1);
    let blk = ((0.005 * rate).round() as usize).max(1);
    onsets
        .iter()
        .map(|&o| {
            let o = o as usize;
            let end = (o + max as usize + 2 * avg).min(n);
            if end <= o {
                return min;
            }
            // Two moving averages over the span (from 2 averages before
            // the onset, so the filter has settled at it).
            let lead = (0.020 * rate) as usize;
            let start = o.saturating_sub(2 * avg + lead);
            let x: Vec<f64> = (start..end).map(|i| l[i] as f64 + r[i] as f64).collect();
            let ma = |v: &[f64]| -> Vec<f64> {
                let mut out = Vec::with_capacity(v.len());
                let mut acc = 0.0;
                for i in 0..v.len() {
                    acc += v[i];
                    if i >= avg {
                        acc -= v[i - avg];
                    }
                    out.push(acc / avg as f64);
                }
                out
            };
            let low = ma(&ma(&x));
            let from = o - start;
            let before = low[from.saturating_sub(lead)..from].iter().map(|v| v.abs()).fold(0.0, f64::max);
            let env: Vec<f64> = low[from..].chunks(blk).map(|c| c.iter().map(|v| v.abs()).fold(0.0, f64::max)).collect();
            let head = ((0.060 * rate) as usize / blk).min(env.len());
            let (pk, at) = env[..head].iter().enumerate().fold((0.0f64, 0usize), |m, (i, &v)| if v > m.0 { (v, i) } else { m });
            if pk <= 0.0 {
                return min;
            }
            let floor = (pk * 0.1).max(before * 2.0);
            let fall = env.iter().enumerate().skip(at).find(|(_, &v)| v < floor).map_or(env.len(), |(i, _)| i);
            ((fall * blk) as u64).clamp(min, max)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hit_over_a_tone_is_found_and_a_kick_has_a_long_body() {
        let rate = 48_000;
        let n = rate as usize * 3;
        let mut x: Vec<f32> = (0..n).map(|i| (echlub_dsp::math::sin(std::f64::consts::TAU * 330.0 * i as f64 / rate as f64) * 0.3) as f32).collect();
        let mut seed = 7u32;
        for &at in &[24_000usize, 60_000] {
            for i in 0..4_000 {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                let noise = (seed >> 8) as f32 / 8_388_608.0 - 1.0;
                x[at + i] += 0.8 * noise * echlub_dsp::math::exp(-(i as f32) / 400.0);
            }
        }
        // A kick: a 2 ms click and 55 Hz decaying over 120 ms. (A body
        // with no click at all over a tone is not found: the detector
        // weights high frequencies, and a pure 55 Hz thump has none.)
        for i in 0..96 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            x[80_000 + i] += 0.6 * ((seed >> 8) as f32 / 8_388_608.0 - 1.0);
        }
        for i in 0..20_000 {
            x[80_000 + i] += (echlub_dsp::math::sin(std::f64::consts::TAU * 55.0 * i as f64 / rate as f64) * echlub_dsp::math::exp(-(i as f64) / 5_760.0)) as f32;
        }
        let on = onsets(&x, &x, rate);
        assert_eq!(on.len(), 3, "{on:?}");
        assert!(on[0].abs_diff(24_000) < 100 && on[1].abs_diff(60_000) < 100 && on[2].abs_diff(80_000) < 200, "{on:?}");
        let b = bodies(&x, &x, rate, &on);
        assert_eq!(b[0], (0.040 * rate as f64) as u64, "noise only: the minimum");
        // 20 dB down at 120 ms x ln 10 = 276 ms: capped at 200 ms.
        assert_eq!(b[2], (0.200 * rate as f64) as u64, "{b:?}");
    }
}
