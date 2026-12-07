//! [`echlub_analysis`] for plain JavaScript (no bindgen): a C API over the
//! module's memory. The page allocates a float buffer with [`web_alloc`],
//! fills it with mono samples, calls [`pluck_analyse`] and reads the JSON
//! it leaves at [`pluck_json_ptr`]. Tension is computed separately
//! ([`pluck_tension`] and friends) so the page can change the length or the
//! wire without analysing again.
//!
//! Build: `cargo build --release -p echlub-analysis-web --target
//! wasm32-unknown-unknown`; the page is `examples/pluck-tension` of the
//! public repository.

use std::alloc::{alloc, dealloc, Layout};
use std::cell::RefCell;
use std::fmt::Write;

use echlub_analysis::partials;
use echlub_analysis::pluck::{self, Pluck};
use echlub_analysis::string::{self, Ends};

thread_local! {
    static JSON: RefCell<String> = const { RefCell::new(String::new()) };
}

/// `len` bytes, 8-aligned, for JavaScript to fill.
#[no_mangle]
pub extern "C" fn web_alloc(len: usize) -> *mut u8 {
    match Layout::from_size_align(len.max(1), 8) {
        // SAFETY: the layout has non-zero size.
        Ok(l) => unsafe { alloc(l) },
        Err(_) => std::ptr::null_mut(),
    }
}

/// # Safety
/// `p` from [`web_alloc`] with the same `len`.
#[no_mangle]
pub unsafe extern "C" fn web_free(p: *mut u8, len: usize) {
    if let (false, Ok(l)) = (p.is_null(), Layout::from_size_align(len.max(1), 8)) {
        // SAFETY: caller contract.
        unsafe { dealloc(p, l) };
    }
}

/// Analyse `len` mono samples at `samples`; returns the length in bytes of
/// the JSON result (an array of plucks, see [`json`]), which stays at
/// [`pluck_json_ptr`] until the next call.
///
/// # Safety
/// `samples` points to `len` initialised `f32`s (from [`web_alloc`]).
#[no_mangle]
pub unsafe extern "C" fn pluck_analyse(
    samples: *const f32,
    len: usize,
    sample_rate: u32,
    max_partials: u32,
    skip_ms: f64,
    max_ms: f64,
) -> usize {
    let x: &[f32] = if samples.is_null() || len == 0 {
        &[]
    } else {
        // SAFETY: caller contract.
        unsafe { std::slice::from_raw_parts(samples, len) }
    };
    let settings = pluck::Settings {
        skip_s: skip_ms / 1000.0,
        max_s: max_ms / 1000.0,
        partials: partials::Settings {
            max_partials: max_partials.max(1) as usize,
            ..partials::Settings::default()
        },
        ..pluck::Settings::default()
    };
    let out = json(&pluck::analyse_take(x, sample_rate, &settings), sample_rate);
    JSON.with(|j| {
        *j.borrow_mut() = out;
        j.borrow().len()
    })
}

/// The JSON left by the last [`pluck_analyse`] (UTF-8).
#[no_mangle]
pub extern "C" fn pluck_json_ptr() -> *const u8 {
    JSON.with(|j| j.borrow().as_ptr())
}

/// Mass per length (kg/m) of a solid round wire.
#[no_mangle]
pub extern "C" fn pluck_mass_per_length(diameter_m: f64, density_kg_m3: f64) -> f64 {
    string::mass_per_length(diameter_m, density_kg_m3)
}

/// Tension (N) from a fitted `f0` and `B`; `clamped` 0 = pinned ends.
#[no_mangle]
pub extern "C" fn pluck_tension(
    fitted_f0_hz: f64,
    inharmonicity: f64,
    clamped: u32,
    length_m: f64,
    mass_per_length: f64,
) -> f64 {
    let ends = if clamped != 0 {
        Ends::Clamped
    } else {
        Ends::Pinned
    };
    string::tension(
        length_m,
        mass_per_length,
        string::flexible_f0(fitted_f0_hz, inharmonicity, ends),
    )
}

/// Tension (N) of an ideal flexible string at `f_hz` (the naive reading).
#[no_mangle]
pub extern "C" fn pluck_ideal_tension(f_hz: f64, length_m: f64, mass_per_length: f64) -> f64 {
    string::tension(length_m, mass_per_length, f_hz)
}

/// Young's modulus (Pa) a measured `B` implies.
#[no_mangle]
pub extern "C" fn pluck_implied_youngs_modulus(
    inharmonicity: f64,
    diameter_m: f64,
    tension_n: f64,
    length_m: f64,
) -> f64 {
    string::implied_youngs_modulus(inharmonicity, diameter_m, tension_n, length_m)
}

/// Points in each pluck's reduced spectrum.
const SPECTRUM_POINTS: usize = 1600;

/// The plucks as JSON:
///
/// ```text
/// [{"onset":s,"from":s,"to":s,"detected":bool,"pitch":Hz|null,"frames":n,
///   "f0":Hz|null,"b":B|null,"fit":cents|null,"bin":Hz|null,
///   "partials":[[n,Hz,dB],...],"spec_hz":Hz,"spec":[dB,...]}]
/// ```
///
/// `spec` covers `0..spec_hz` in equal steps, each the loudest bin it spans.
pub fn json(plucks: &[Pluck], sample_rate: u32) -> String {
    let mut s = String::from("[");
    for (i, p) in plucks.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        let r = p.partials.as_ref();
        let _ = write!(
            s,
            "{{\"onset\":{},\"from\":{},\"to\":{},\"detected\":{},\"pitch\":{},\"frames\":{},\"f0\":{},\"b\":{},\"fit\":{},\"bin\":{},\"partials\":[",
            num(p.onset_s),
            num(p.from_s),
            num(p.to_s),
            p.detected,
            opt(p.pitch_hz),
            p.pitched_frames,
            opt(r.map(|r| r.f0_hz)),
            opt(r.and_then(|r| r.inharmonicity)),
            opt(r.filter(|r| r.inharmonicity.is_some()).map(|r| r.fit_error_cents)),
            opt(r.map(|r| r.bin_hz)),
        );
        for (k, q) in r.map_or(&[][..], |r| &r.partials[..]).iter().enumerate() {
            if k > 0 {
                s.push(',');
            }
            let _ = write!(s, "[{},{},{}]", q.number, num(q.freq_hz), num(q.level_db));
        }
        // Up to a little past the last partial found (or ten times the
        // pitch), never past Nyquist.
        let top = r
            .and_then(|r| r.partials.last().map(|q| q.freq_hz * 1.15))
            .or(p.pitch_hz.map(|f| f * 10.0))
            .unwrap_or(5000.0)
            .min(sample_rate as f64 / 2.0);
        let _ = write!(s, "],\"spec_hz\":{},\"spec\":[", num(top));
        if let Some(spec) = &p.spectrum {
            for (k, v) in spec.reduced(top, SPECTRUM_POINTS).iter().enumerate() {
                if k > 0 {
                    s.push(',');
                }
                let _ = write!(s, "{}", num((v * 10.0).round() / 10.0));
            }
        }
        s.push_str("]}");
    }
    s.push(']');
    s
}

fn num(v: f64) -> String {
    if v.is_finite() {
        format!("{v}")
    } else {
        "null".into()
    }
}

fn opt(v: Option<f64>) -> String {
    v.map_or("null".into(), num)
}

#[cfg(test)]
mod tests {
    use super::*;
    use echlub_analysis::testsignal::harmonic_tone;

    #[test]
    fn json_of_a_tone_and_of_nothing() {
        let mut x = vec![0.0f32; 24_000];
        x.extend(harmonic_tone(48_000, 0.8, |_| 330.0, 0.3, 8));
        let j = json(
            &pluck::analyse_take(&x, 48_000, &pluck::Settings::default()),
            48_000,
        );
        assert!(
            j.starts_with("[{\"onset\":") && j.ends_with("]}]"),
            "{}",
            &j[..200.min(j.len())]
        );
        assert!(j.contains("\"partials\":[[1,") && !j.contains("NaN") && !j.contains("inf"));
        assert_eq!(json(&[], 48_000), "[]");
    }

    #[test]
    fn tension_matches_the_crate() {
        let mu = pluck_mass_per_length(0.002, string::STAINLESS_DENSITY);
        let t = pluck_tension(345.0, 0.018, 0, 0.29, mu);
        assert_eq!(t, string::tension(0.29, mu, 345.0));
        assert!(pluck_tension(345.0, 0.018, 1, 0.29, mu) < t);
    }
}
