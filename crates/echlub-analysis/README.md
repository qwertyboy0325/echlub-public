# echlub-analysis

Analysis of recorded sound, on plain `f32` sample buffers. No I/O, no
threads; builds for `wasm32-unknown-unknown`.

| Module | What it does |
| --- | --- |
| `window` | Analysis windows (rectangle, Hann, Hamming, Blackman-Harris, flat-top) with their coherent gain, noise bandwidth and sidelobe envelope. |
| `spectrum` | The spectrum of a stretch, scaled as sine amplitude (a sine of amplitude `A` reads `A`) and as power per bin (summing a band gives its mean square). |
| `peaks` | The tones that stand out of a spectrum, placed between bins; sidelobes and skirt ripples of louder peaks left out. |
| `bands` | Octave and fractional-octave band levels on the IEC 61260 base-10 centres (brick-wall bins, not a meter's filters). |
| `stft` | Spectrograms. |
| `loudness` | ITU-R BS.1770-4 / EBU R128 on a buffer: K-weighting designed for the actual sample rate, momentary (400 ms) and short-term (3 s) series and maxima, integrated loudness with the -70 LUFS and -10 LU gates, loudness range (Tech 3342), sample peak and 4x true peak. Mono or stereo, any rate. |
| `stereo` | Phase correlation, mid/side levels, width (S/M in dB), left/right balance and goniometer points, for a whole buffer or as a windowed series. |
| `modal` | A ringing sound as a sum of decaying sines: each mode's frequency, decay rate (T60, Q), amplitude and phase, by a matrix pencil fit in a narrow band around each peak, with a spread from fits on three parts of the mode's life. Separates modes closer than the FFT resolves. |
| `pitch` | Monophonic pitch tracking (YIN, de Cheveigné & Kawahara 2002) with an octave check and level gating. |
| `hits` | Hits in a recording: sudden level rises over the noise floor, each with low/high band energy shares, spectral centroid, zero-crossing rate, decay time and number of bursts. |
| `onset` | Onsets of a stereo source and how long each hit's low body lasts. |
| `partials` | The partials of a ringing tone and a stiff-string fit `f_n = n f0 sqrt(1 + B n^2)` (least squares, a straight line in `n^2`). |
| `string` | Tension from `f0`, length and mass per length; the clamped-end correction; expected inharmonicity and the Young's modulus a measured `B` implies. |
| `filter`, `stats`, `units`, `testsignal` | Biquads, percentiles, Hz/MIDI/cents/dB, deterministic test signals. |

## From the command line

[`echlub-analysis-cli`](../echlub-analysis-cli) (`echlub-analyze`) runs
every module on WAV, AIFF or CAF files and writes CSV or JSON.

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

- `window`, `spectrum`, `peaks`, `bands`, `stft` and `modal` are tested
  against signals whose answer is known: sines between bins, white noise,
  decaying modes in noise (frequency within 0.01 Hz, decay rate and
  amplitude within 2 %, two modes 4 Hz apart in half a second separated).
  They have not yet been compared with another tool on real recordings.
- `loudness` is tested on the EBU Tech 3341 / 3342 cases that can be
  generated in code (-23 dBFS stereo sine = -23.0 LUFS at 44.1, 48 and
  96 kHz, gating, maxima independent of where a tone starts, stepped
  signals of 5, 10, 15 and 20 LU range), on the 48 kHz K-weighting table
  of the Recommendation, and against a plain step-by-step implementation
  of the same equations on noise (agreement to 1e-9 LU). The EBU's own
  test files were not used; the weighting at other sample rates is a
  design from the analogue prototype (997 Hz gain within 0.03 dB of the
  48 kHz value), not a published table. `stereo` is tested on constructed
  signals.
- `pitch` and `hits` were tuned on voices and on synthesised mouth and
  hand sounds; for other sources their thresholds are starting points.
- `partials` and `string` are tested on synthetic stiff-wire plucks only
  (`tests/spoke.rs`: three plucks in noise, tension recovered within
  0.2 %). Real strings, with rim coupling and crossing spokes, have not
  been measured.

Licence: MIT OR Apache-2.0.
