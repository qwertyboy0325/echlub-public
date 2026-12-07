//! `echlub-analyze`: echlub-analysis on audio files, one table out (CSV,
//! or JSON with `--json`). Several files make one table with a `file`
//! column, so a batch is one command.
//!
//! ```text
//! echlub-analyze <command> FILE... [options]
//! ```
//!
//! Run without arguments for the commands and their options.

use std::collections::HashMap;
use std::process::ExitCode;

use echlub_analysis::modal;
use echlub_analysis::partials;
use echlub_analysis::peaks;
use echlub_analysis::pitch::{self, YinConfig};
use echlub_analysis::pluck;
use echlub_analysis::spectrum::{self, amp_db, Spectrum};
use echlub_analysis::stft;
use echlub_analysis::string::{self, Ends};
use echlub_analysis::window::Window;
use echlub_analysis::{bands, hits};

const USAGE: &str = "\
echlub-analyze <command> FILE... [options]     (WAV, AIFF or CAF; CSV out)

commands:
  info         length, rate, channels, peak, RMS, crest factor
  spectrum     amplitude spectrum (one file)        --max-hz --points
  peaks        tones that stand out                 --count --min-prominence --min-hz --max-hz
  bands        octave / fractional-octave levels    --fraction 1|3|6|12|24 --min-hz --max-hz
  spectrogram  frames x frequency, long format      --frame --hop --max-hz --points (one file)
  pitch        YIN pitch track                      --min-hz --max-hz --hop-ms --gate-db
  hits         hits (sudden rises) and their features
  modes        decaying modes: frequency, decay, T60, Q, amplitude, phase
               (matrix pencil)                      --count --min-hz --max-hz --order --min-prominence --range
  pluck        plucked-string tension, hit by hit   --length M (--diameter M [--density KG/M3] | --mu KG/M)
                                                    --partials --max-seconds --skip-ms

options for every command:
  --channel mix|left|right   which channel (default mix: the mean of both)
  --start S --duration S     analyse only this stretch, seconds
  --window hann|hamming|blackman-harris|flat-top|rect   (spectrum, peaks, bands; default hann)
  --pad N                    zero padding factor (default 4)
  --json                     JSON (an array of objects) instead of CSV
";

/// One cell of the output table.
enum V {
    N(f64),
    T(String),
}

struct Table {
    columns: Vec<&'static str>,
    rows: Vec<Vec<V>>,
}

impl Table {
    fn new(columns: &[&'static str]) -> Table {
        Table {
            columns: columns.to_vec(),
            rows: Vec::new(),
        }
    }

    fn print(&self, json: bool) {
        if json {
            println!("[");
            for (i, r) in self.rows.iter().enumerate() {
                let cells: Vec<String> = self
                    .columns
                    .iter()
                    .zip(r)
                    .map(|(c, v)| format!("\"{c}\": {}", json_value(v)))
                    .collect();
                println!(
                    "  {{{}}}{}",
                    cells.join(", "),
                    if i + 1 < self.rows.len() { "," } else { "" }
                );
            }
            println!("]");
        } else {
            println!("{}", self.columns.join(","));
            for r in &self.rows {
                let cells: Vec<String> = r.iter().map(csv_value).collect();
                println!("{}", cells.join(","));
            }
        }
    }
}

/// Nine significant figures, shortest form; non-finite numbers are empty.
fn num(x: f64) -> Option<String> {
    if !x.is_finite() {
        return None;
    }
    if x == 0.0 {
        return Some("0".into());
    }
    let digits = 9 - 1 - x.abs().log10().floor() as i32;
    let r = if digits > 0 {
        let p = 10f64.powi(digits.min(300));
        (x * p).round() / p
    } else {
        x
    };
    Some(format!("{r}"))
}

fn csv_value(v: &V) -> String {
    match v {
        V::N(x) => num(*x).unwrap_or_default(),
        V::T(s) if s.contains([',', '"', '\n']) => format!("\"{}\"", s.replace('"', "\"\"")),
        V::T(s) => s.clone(),
    }
}

fn json_value(v: &V) -> String {
    match v {
        V::N(x) => num(*x).unwrap_or_else(|| "null".into()),
        V::T(s) => {
            let mut o = String::from("\"");
            for ch in s.chars() {
                match ch {
                    '"' => o.push_str("\\\""),
                    '\\' => o.push_str("\\\\"),
                    c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
                    c => o.push(c),
                }
            }
            o.push('"');
            o
        }
    }
}

struct Args {
    command: String,
    files: Vec<String>,
    opts: HashMap<String, String>,
    json: bool,
}

impl Args {
    fn parse(argv: Vec<String>) -> Result<Args, String> {
        let mut it = argv.into_iter();
        let command = it.next().ok_or("no command")?;
        let mut a = Args {
            command,
            files: Vec::new(),
            opts: HashMap::new(),
            json: false,
        };
        while let Some(x) = it.next() {
            if x == "--json" {
                a.json = true;
            } else if let Some(key) = x.strip_prefix("--") {
                let v = it.next().ok_or(format!("--{key} needs a value"))?;
                a.opts.insert(key.to_string(), v);
            } else {
                a.files.push(x);
            }
        }
        Ok(a)
    }

    fn f(&self, key: &str, default: f64) -> Result<f64, String> {
        match self.opts.get(key) {
            None => Ok(default),
            Some(v) => v.parse().map_err(|_| format!("--{key}: not a number: {v}")),
        }
    }

    fn opt_f(&self, key: &str) -> Result<Option<f64>, String> {
        self.opts
            .get(key)
            .map(|v| v.parse().map_err(|_| format!("--{key}: not a number: {v}")))
            .transpose()
    }

    fn window(&self) -> Result<Window, String> {
        match self.opts.get("window") {
            None => Ok(Window::Hann),
            Some(w) => Window::parse(w).ok_or(format!("--window: unknown window {w}")),
        }
    }

    fn spec_settings(&self) -> Result<spectrum::Settings, String> {
        Ok(spectrum::Settings {
            window: self.window()?,
            zero_pad: self.f("pad", 4.0)?.max(1.0) as usize,
        })
    }

    /// Every option the command does not take is an error.
    fn only(&self, allowed: &[&str]) -> Result<(), String> {
        const COMMON: [&str; 6] = ["channel", "start", "duration", "window", "pad", "json"];
        for k in self.opts.keys() {
            if !allowed.contains(&k.as_str()) && !COMMON.contains(&k.as_str()) {
                return Err(format!("{}: unknown option --{k}", self.command));
            }
        }
        Ok(())
    }
}

struct Audio {
    name: String,
    rate: u32,
    channels: u16,
    /// The chosen channel (or the mix) over the chosen stretch.
    x: Vec<f32>,
}

fn load(path: &str, a: &Args) -> Result<Audio, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let (d, rate) = echlub_audiofile::wav::decode(&bytes)
        .map_err(|e| format!("{e:?}"))
        .or_else(|_| echlub_audiofile::aiff::decode(&bytes).map_err(|e| format!("{e:?}")))
        .or_else(|_| echlub_audiofile::caf::decode(&bytes).map_err(|e| format!("{e:?}")))
        .map_err(|_| format!("{path}: not a WAV, AIFF or CAF file this reader takes"))?;
    let ch = d.channels.max(1) as usize;
    let pick = a.opts.get("channel").map_or("mix", String::as_str);
    let mono: Vec<f32> = match (pick, ch) {
        ("mix", _) => d
            .samples
            .chunks_exact(ch)
            .map(|f| f.iter().sum::<f32>() / ch as f32)
            .collect(),
        ("left", _) => d.samples.chunks_exact(ch).map(|f| f[0]).collect(),
        ("right", 1) => return Err(format!("{path}: mono file has no right channel")),
        ("right", _) => d.samples.chunks_exact(ch).map(|f| f[1]).collect(),
        (other, _) => return Err(format!("--channel: {other} is not mix, left or right")),
    };
    let start = (a.f("start", 0.0)?.max(0.0) * rate as f64) as usize;
    let end = match a.opt_f("duration")? {
        Some(s) => start + (s.max(0.0) * rate as f64) as usize,
        None => mono.len(),
    };
    let x = mono[start.min(mono.len())..end.min(mono.len())].to_vec();
    Ok(Audio {
        name: path.to_string(),
        rate,
        channels: d.channels,
        x,
    })
}

fn run(a: &Args) -> Result<Table, String> {
    if a.files.is_empty() {
        return Err("no file given".into());
    }
    let one_file = |what: &str| {
        if a.files.len() > 1 {
            Err(format!("{what} takes one file"))
        } else {
            Ok(())
        }
    };
    let audio: Vec<Audio> = a
        .files
        .iter()
        .map(|f| load(f, a))
        .collect::<Result<_, _>>()?;
    let file = |au: &Audio| V::T(au.name.clone());
    match a.command.as_str() {
        "info" => {
            a.only(&[])?;
            let mut t = Table::new(&[
                "file",
                "seconds",
                "sample_rate",
                "channels",
                "peak_db",
                "rms_db",
                "crest_db",
            ]);
            for au in &audio {
                let peak = au.x.iter().fold(0f32, |m, v| m.max(v.abs())) as f64;
                let ms = au.x.iter().map(|&v| (v as f64) * (v as f64)).sum::<f64>()
                    / au.x.len().max(1) as f64;
                let rms_db = 10.0 * ms.max(1e-30).log10();
                t.rows.push(vec![
                    file(au),
                    V::N(au.x.len() as f64 / au.rate as f64),
                    V::N(au.rate as f64),
                    V::N(au.channels as f64),
                    V::N(amp_db(peak)),
                    V::N(rms_db),
                    V::N(amp_db(peak) - rms_db),
                ]);
            }
            Ok(t)
        }
        "spectrum" => {
            a.only(&["max-hz", "points"])?;
            one_file("spectrum")?;
            let au = &audio[0];
            let spec = Spectrum::of(&au.x, au.rate, &a.spec_settings()?)
                .ok_or("too short for a spectrum")?;
            let max_hz = a.f("max-hz", au.rate as f64 / 2.0)?;
            let mut t = Table::new(&["hz", "amplitude_db"]);
            match a.opt_f("points")? {
                Some(p) => {
                    let r = spec.reduced_db(max_hz, p as usize);
                    let step = max_hz / r.len() as f64;
                    for (i, db) in r.into_iter().enumerate() {
                        t.rows.push(vec![V::N(i as f64 * step), V::N(db)]);
                    }
                }
                None => {
                    for (k, &amp) in spec.amplitude.iter().enumerate() {
                        let hz = spec.freq(k as f64);
                        if hz > max_hz {
                            break;
                        }
                        t.rows.push(vec![V::N(hz), V::N(amp_db(amp))]);
                    }
                }
            }
            Ok(t)
        }
        "peaks" => {
            a.only(&["count", "min-prominence", "min-hz", "max-hz", "range"])?;
            let mut t = Table::new(&["file", "rank", "hz", "level_db", "prominence_db"]);
            for au in &audio {
                let Some(spec) = Spectrum::of(&au.x, au.rate, &a.spec_settings()?) else {
                    continue;
                };
                let d = peaks::Settings::default();
                let s = peaks::Settings {
                    max_peaks: a.f("count", d.max_peaks as f64)? as usize,
                    min_prominence_db: a.f("min-prominence", d.min_prominence_db)?,
                    range_db: a.f("range", d.range_db)?,
                    min_hz: a.f("min-hz", d.min_hz)?,
                    max_hz: a.f("max-hz", d.max_hz)?,
                    ..d
                };
                for (i, p) in peaks::find(&spec, &s).iter().enumerate() {
                    t.rows.push(vec![
                        file(au),
                        V::N(i as f64 + 1.0),
                        V::N(p.freq_hz),
                        V::N(p.level_db),
                        V::N(p.prominence_db),
                    ]);
                }
            }
            Ok(t)
        }
        "bands" => {
            a.only(&["fraction", "min-hz", "max-hz"])?;
            let mut t = Table::new(&[
                "file",
                "nominal_hz",
                "centre_hz",
                "lo_hz",
                "hi_hz",
                "level_db",
                "bins",
            ]);
            let fraction = a.f("fraction", 3.0)? as u32;
            for au in &audio {
                let Some(spec) = Spectrum::of(&au.x, au.rate, &a.spec_settings()?) else {
                    continue;
                };
                for b in bands::levels(
                    &spec,
                    fraction,
                    a.f("min-hz", 20.0)?,
                    a.f("max-hz", 20_000.0)?,
                ) {
                    t.rows.push(vec![
                        file(au),
                        V::N(b.nominal_hz),
                        V::N(b.centre_hz),
                        V::N(b.lo_hz),
                        V::N(b.hi_hz),
                        V::N(b.level_db),
                        V::N(b.bins as f64),
                    ]);
                }
            }
            Ok(t)
        }
        "spectrogram" => {
            a.only(&["frame", "hop", "max-hz", "points"])?;
            one_file("spectrogram")?;
            let au = &audio[0];
            let d = stft::Settings::default();
            let s = stft::Settings {
                frame: a.f("frame", d.frame as f64)? as usize,
                hop: a.f("hop", d.hop as f64)? as usize,
                window: a.window()?,
                zero_pad: a.f("pad", 1.0)?.max(1.0) as usize,
            };
            let g = stft::spectrogram(&au.x, au.rate, &s);
            let max_hz = a.f("max-hz", au.rate as f64 / 2.0)?;
            let last =
                ((max_hz / g.bin_hz) as usize + 1).min(g.frames.first().map_or(0, |f| f.len()));
            let points = (a.f("points", 256.0)? as usize).clamp(1, last.max(1));
            let mut t = Table::new(&["time_s", "hz", "amplitude_db"]);
            for (i, f) in g.frames.iter().enumerate() {
                for p in 0..points {
                    let (lo, hi) = (
                        p * last / points,
                        ((p + 1) * last / points)
                            .max(p * last / points + 1)
                            .min(last),
                    );
                    let db = f[lo..hi].iter().copied().fold(f32::NEG_INFINITY, f32::max);
                    t.rows.push(vec![
                        V::N(g.time_s(i)),
                        V::N(lo as f64 * g.bin_hz),
                        V::N(db as f64),
                    ]);
                }
            }
            Ok(t)
        }
        "pitch" => {
            a.only(&["min-hz", "max-hz", "hop-ms", "gate-db"])?;
            let mut t = Table::new(&["file", "time_s", "hz", "aperiodicity", "rms_db"]);
            for au in &audio {
                let min_hz = a.f("min-hz", 50.0)?;
                let cfg = YinConfig {
                    // At least two periods of the lowest pitch.
                    window: ((2.0 * au.rate as f64 / min_hz) as usize)
                        .max(YinConfig::voice(au.rate).window),
                    min_f0_hz: min_hz as f32,
                    max_f0_hz: a.f("max-hz", 2000.0)? as f32,
                    ..YinConfig::voice(au.rate)
                };
                let hop = ((a.f("hop-ms", 10.0)? / 1000.0 * au.rate as f64) as usize).max(1);
                for fr in pitch::track(&au.x, cfg, hop, a.f("gate-db", -50.0)?) {
                    let (hz, ap) = fr.pitch.map_or((f64::NAN, f64::NAN), |p| {
                        (p.f0_hz as f64, p.aperiodicity as f64)
                    });
                    t.rows.push(vec![
                        file(au),
                        V::N(fr.time_s),
                        V::N(hz),
                        V::N(ap),
                        V::N(fr.rms_db),
                    ]);
                }
            }
            Ok(t)
        }
        "hits" => {
            a.only(&[])?;
            let mut t = Table::new(&[
                "file",
                "time_s",
                "strength_db",
                "centroid_hz",
                "duration_ms",
                "low_ratio",
                "high_ratio",
                "zero_crossing_hz",
                "bursts",
            ]);
            for au in &audio {
                for h in hits::detect(&au.x, au.rate) {
                    let f = h.features;
                    t.rows.push(vec![
                        file(au),
                        V::N(h.time_s),
                        V::N(amp_db(h.strength)),
                        V::N(f.centroid_hz),
                        V::N(f.duration_ms),
                        V::N(f.low_ratio),
                        V::N(f.high_ratio),
                        V::N(f.zero_crossing_hz),
                        V::N(f.bursts),
                    ]);
                }
            }
            Ok(t)
        }
        "modes" => {
            a.only(&[
                "count",
                "min-hz",
                "max-hz",
                "order",
                "min-prominence",
                "range",
                "min-band-hz",
            ])?;
            let mut t = Table::new(&[
                "file",
                "hz",
                "decay_per_s",
                "t60_s",
                "q",
                "level_db",
                "phase_rad",
                "hz_spread",
                "decay_spread",
                "snr_db",
            ]);
            for au in &audio {
                let d = modal::Settings::default();
                let s = modal::Settings {
                    max_peaks: a.f("count", d.max_peaks as f64)? as usize,
                    min_hz: a.f("min-hz", d.min_hz)?,
                    max_hz: a.f("max-hz", d.max_hz)?,
                    min_prominence_db: a.f("min-prominence", d.min_prominence_db)?,
                    range_db: a.f("range", d.range_db)?,
                    order: a.f("order", d.order as f64)? as usize,
                    min_band_hz: a.f("min-band-hz", d.min_band_hz)?,
                };
                for m in modal::analyse(&au.x, au.rate, &s) {
                    t.rows.push(vec![
                        file(au),
                        V::N(m.freq_hz),
                        V::N(m.decay_per_s),
                        V::N(m.t60_s()),
                        V::N(m.q()),
                        V::N(m.level_db()),
                        V::N(m.phase_rad),
                        V::N(m.freq_spread_hz.unwrap_or(f64::NAN)),
                        V::N(m.decay_spread_per_s.unwrap_or(f64::NAN)),
                        V::N(m.snr_db),
                    ]);
                }
            }
            Ok(t)
        }
        "pluck" => {
            a.only(&[
                "length",
                "diameter",
                "density",
                "mu",
                "partials",
                "max-seconds",
                "skip-ms",
            ])?;
            let length = a.opt_f("length")?;
            let diameter = a.opt_f("diameter")?;
            let density = a.f("density", string::STAINLESS_DENSITY)?;
            let mu = match a.opt_f("mu")? {
                Some(m) => Some(m),
                None => diameter.map(|d| string::mass_per_length(d, density)),
            };
            let ps = pluck::Settings::default();
            let s = pluck::Settings {
                skip_s: a.f("skip-ms", ps.skip_s * 1000.0)? / 1000.0,
                max_s: a.f("max-seconds", ps.max_s)?,
                partials: partials::Settings {
                    max_partials: a.f("partials", ps.partials.max_partials as f64)? as usize,
                    ..ps.partials
                },
                ..ps
            };
            let mut t = Table::new(&[
                "file",
                "pluck",
                "onset_s",
                "detected",
                "pitch_hz",
                "f1_hz",
                "f0_hz",
                "b",
                "fit_cents",
                "partials",
                "tension_pinned_n",
                "tension_clamped_n",
                "tension_ideal_n",
                "e_pinned_gpa",
                "e_clamped_gpa",
            ]);
            for au in &audio {
                for (i, p) in pluck::analyse_take(&au.x, au.rate, &s).iter().enumerate() {
                    let r = p.partials.as_ref();
                    let f1 = r.map_or(f64::NAN, |r| r.partials[0].freq_hz);
                    let b = r.and_then(|r| r.inharmonicity);
                    let mut tension = [f64::NAN; 3];
                    let mut e = [f64::NAN; 2];
                    if let (Some(r), Some(b), Some(l), Some(mu)) = (r, b, length, mu) {
                        for (j, ends) in [Ends::Pinned, Ends::Clamped].into_iter().enumerate() {
                            tension[j] =
                                string::tension(l, mu, string::flexible_f0(r.f0_hz, b, ends));
                            if let Some(d) = diameter {
                                e[j] = string::implied_youngs_modulus(b, d, tension[j], l) / 1e9;
                            }
                        }
                    }
                    if let (Some(l), Some(mu)) = (length, mu) {
                        tension[2] = string::tension(l, mu, f1);
                    }
                    t.rows.push(vec![
                        file(au),
                        V::N(i as f64 + 1.0),
                        V::N(p.onset_s),
                        V::N(if p.detected { 1.0 } else { 0.0 }),
                        V::N(p.pitch_hz.unwrap_or(f64::NAN)),
                        V::N(f1),
                        V::N(r.map_or(f64::NAN, |r| r.f0_hz)),
                        V::N(b.unwrap_or(f64::NAN)),
                        V::N(r.map_or(f64::NAN, |r| r.fit_error_cents)),
                        V::N(r.map_or(0.0, |r| r.partials.len() as f64)),
                        V::N(tension[0]),
                        V::N(tension[1]),
                        V::N(tension[2]),
                        V::N(e[0]),
                        V::N(e[1]),
                    ]);
                }
            }
            Ok(t)
        }
        other => Err(format!("unknown command {other}")),
    }
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.is_empty() || matches!(argv[0].as_str(), "-h" | "--help" | "help") {
        print!("{USAGE}");
        return if argv.is_empty() {
            ExitCode::from(2)
        } else {
            ExitCode::SUCCESS
        };
    }
    let args = match Args::parse(argv) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(&args) {
        Ok(t) => {
            t.print(args.json);
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("echlub-analyze: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_keep_nine_significant_figures() {
        assert_eq!(num(1312.000123456).as_deref(), Some("1312.00012"));
        assert_eq!(num(0.000123456789123).as_deref(), Some("0.000123456789"));
        assert_eq!(num(f64::NAN), None);
        assert_eq!(num(0.0).as_deref(), Some("0"));
    }

    #[test]
    fn text_cells_are_escaped() {
        assert_eq!(csv_value(&V::T("a,b".into())), "\"a,b\"");
        assert_eq!(json_value(&V::T("x\"y\\".into())), "\"x\\\"y\\\\\"");
    }

    #[test]
    fn options_are_checked_per_command() {
        let a = Args::parse(
            ["peaks", "f.wav", "--count", "5", "--json"]
                .map(String::from)
                .to_vec(),
        )
        .unwrap();
        assert!(a.json && a.only(&["count"]).is_ok() && a.only(&[]).is_err());
        assert_eq!(a.f("count", 1.0).unwrap(), 5.0);
    }
}
