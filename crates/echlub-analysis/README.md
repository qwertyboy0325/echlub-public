# echlub-analysis

Analysis of recorded sound, on plain `f32` sample buffers. No I/O, no
threads; builds for `wasm32-unknown-unknown`.

| Module | What it does |
| --- | --- |
| `pitch` | Monophonic pitch tracking (YIN, de Cheveigné & Kawahara 2002) with an octave check and level gating. |
| `hits` | Hits in a recording: sudden level rises over the noise floor, each with low/high band energy shares, spectral centroid, zero-crossing rate, decay time and number of bursts. |
| `onset` | Onsets of a stereo source and how long each hit's low body lasts. |
| `partials` | The partials of a ringing tone and a stiff-string fit `f_n = n f0 sqrt(1 + B n^2)` (least squares, a straight line in `n^2`). |
| `string` | Tension from `f0`, length and mass per length; the clamped-end correction; expected inharmonicity and the Young's modulus a measured `B` implies. |
| `filter`, `stats`, `units`, `testsignal` | Biquads, percentiles, Hz/MIDI/cents/dB, deterministic test signals. |

## A plucked string's tension

```text
cargo run --release -p echlub-analysis --example pluck -- spoke.wav \
    --length 0.29 --diameter 0.002
```

For each pluck in the file it prints the YIN pitch, every partial found
(and how many cents it sits above the whole multiple of the first), the
fitted `f0` and `B`, and the tension for pinned and for clamped ends, next
to the naive reading from the first partial alone.

Why the fit matters: tension goes with the square of frequency, so a 1 %
frequency error is a 2 % tension error. A 2 mm steel spoke at about
1000 N has `B` near 0.018: its first partial is already about 16 cents
sharp of the flexible-string value, and with clamped ends the whole series
is raised by about 9 %. Which end model describes a real spoke, and which
length vibrates, is for a calibration against a tension meter to settle.

## Status

- `pitch` and `hits` were tuned on voices and on synthesised mouth and
  hand sounds; for other sources their thresholds are starting points.
- `partials` and `string` are tested on synthetic stiff-wire plucks only
  (`tests/spoke.rs`: three plucks in noise, tension recovered within
  0.2 %). Real strings, with rim coupling and crossing spokes, have not
  been measured.

Licence: MIT OR Apache-2.0.
