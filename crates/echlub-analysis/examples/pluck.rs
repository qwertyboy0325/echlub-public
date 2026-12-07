//! Plucked-string report: for each hit in a WAV file, its pitch, its
//! partials, the fitted stiff-string series and, given the string's length
//! and mass, its tension.
//!
//! ```text
//! cargo run --release -p echlub-analysis --example pluck -- take.wav \
//!     [--length 0.29] [--diameter 0.002 [--density 7930] | --mu 0.0249] \
//!     [--partials 16] [--max-seconds 1.0] [--skip-ms 20]
//! ```
//!
//! Without `--length` and a mass it stops at the frequencies. Tension is
//! printed for both end models (see `echlub_analysis::string`); which one
//! fits a given string is for a calibration against a tension meter to
//! decide.

use std::process::ExitCode;

use echlub_analysis::partials;
use echlub_analysis::pluck;
use echlub_analysis::string::{self, Ends};

struct Args {
    path: String,
    length_m: Option<f64>,
    mu: Option<f64>,
    diameter_m: Option<f64>,
    density: f64,
    partials: usize,
    max_seconds: f64,
    skip_ms: f64,
}

fn parse() -> Result<Args, String> {
    let mut a = Args {
        path: String::new(),
        length_m: None,
        mu: None,
        diameter_m: None,
        density: string::STAINLESS_DENSITY,
        partials: 16,
        max_seconds: 1.0,
        skip_ms: 20.0,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut num = |name: &str| -> Result<f64, String> {
            it.next()
                .and_then(|v| v.parse().ok())
                .ok_or(format!("{name} needs a number"))
        };
        match arg.as_str() {
            "--length" => a.length_m = Some(num("--length")?),
            "--mu" => a.mu = Some(num("--mu")?),
            "--diameter" => a.diameter_m = Some(num("--diameter")?),
            "--density" => a.density = num("--density")?,
            "--partials" => a.partials = num("--partials")? as usize,
            "--max-seconds" => a.max_seconds = num("--max-seconds")?,
            "--skip-ms" => a.skip_ms = num("--skip-ms")?,
            "-h" | "--help" => return Err(String::new()),
            p if a.path.is_empty() && !p.starts_with("--") => a.path = p.to_string(),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    if a.path.is_empty() {
        return Err("no WAV file given".into());
    }
    Ok(a)
}

fn main() -> ExitCode {
    let args = match parse() {
        Ok(a) => a,
        Err(e) => {
            if !e.is_empty() {
                eprintln!("{e}");
            }
            eprintln!("usage: pluck FILE.wav [--length M] [--diameter M [--density KG_M3] | --mu KG_M] [--partials N] [--max-seconds S] [--skip-ms MS]");
            return ExitCode::from(2);
        }
    };
    let bytes = match std::fs::read(&args.path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("{}: {e}", args.path);
            return ExitCode::FAILURE;
        }
    };
    let (decoded, rate) = match echlub_audiofile::wav::decode(&bytes) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{}: not a WAV this reader takes ({e:?})", args.path);
            return ExitCode::FAILURE;
        }
    };
    let ch = decoded.channels.max(1) as usize;
    let mono: Vec<f32> = decoded
        .samples
        .chunks_exact(ch)
        .map(|f| f.iter().sum::<f32>() / ch as f32)
        .collect();
    println!(
        "{}: {:.2} s, {} Hz, {} channel(s)",
        args.path,
        mono.len() as f64 / rate as f64,
        rate,
        ch
    );

    let mu = args.mu.or(args
        .diameter_m
        .map(|d| string::mass_per_length(d, args.density)));
    let settings = pluck::Settings {
        skip_s: args.skip_ms / 1000.0,
        max_s: args.max_seconds,
        partials: partials::Settings {
            max_partials: args.partials,
            ..partials::Settings::default()
        },
        ..pluck::Settings::default()
    };
    let plucks = pluck::analyse_take(&mono, rate, &settings);
    if plucks.first().is_some_and(|p| !p.detected) {
        println!("no hit detected; analysing from where the sound starts");
    }
    for (i, p) in plucks.iter().enumerate() {
        println!();
        println!(
            "hit {} at {:.3} s, analysing {:.0} ms",
            i + 1,
            p.onset_s,
            (p.to_s - p.from_s) * 1000.0
        );
        let Some(guess) = p.pitch_hz else {
            println!("  no steady pitch (YIN found none)");
            continue;
        };
        println!(
            "  YIN pitch: {guess:.2} Hz (median of {} frames)",
            p.pitched_frames
        );
        let Some(r) = &p.partials else {
            println!("  no partial stands out near {guess:.1} Hz");
            continue;
        };
        let f1 = r.partials[0].freq_hz;
        println!("  partials (bins {:.3} Hz before interpolation):", r.bin_hz);
        println!("     n       Hz   f_n/(n f1)  off n*f1 (cents)   level dB");
        for q in &r.partials {
            let ratio = q.freq_hz / (q.number as f64 * f1);
            println!(
                "  {:>4} {:>9.2} {:>11.5} {:>17.1} {:>10.1}",
                q.number,
                q.freq_hz,
                ratio,
                1200.0 * ratio.log2(),
                q.level_db
            );
        }
        let Some(b) = r.inharmonicity else {
            println!("  fewer than 3 partials: no stiffness fit; f1 = {f1:.2} Hz");
            continue;
        };
        println!(
            "  fit f_n = n f0 sqrt(1 + B n^2): f0 = {:.3} Hz, B = {b:.6}, rms {:.2} cents",
            r.f0_hz, r.fit_error_cents
        );
        let (Some(l), Some(mu)) = (args.length_m, mu) else {
            continue;
        };
        for (name, ends) in [("pinned ", Ends::Pinned), ("clamped", Ends::Clamped)] {
            let f0 = string::flexible_f0(r.f0_hz, b, ends);
            let t = string::tension(l, mu, f0);
            let e = args
                .diameter_m
                .map(|d| {
                    format!(
                        ", implied E {:.0} GPa",
                        string::implied_youngs_modulus(b, d, t, l) / 1e9
                    )
                })
                .unwrap_or_default();
            println!(
                "  tension, {name} ends: {t:.0} N = {:.1} kgf (f0 {f0:.2} Hz{e})",
                t / string::G
            );
        }
        let naive = string::tension(l, mu, f1);
        println!(
            "  (ideal string from f1 alone: {naive:.0} N = {:.1} kgf)",
            naive / string::G
        );
    }
    ExitCode::SUCCESS
}
