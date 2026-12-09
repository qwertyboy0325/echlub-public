# echlub-analysis-cli

`echlub-analyze`: [`echlub-analysis`](../echlub-analysis) on audio files
from the command line. WAV, AIFF or CAF in; one table out, CSV by default
or JSON with `--json`. Several files give one table with a `file` column,
so a batch is one command and the result opens straight in a spreadsheet,
pandas or MATLAB.

```text
cargo install --path crates/echlub-analysis-cli      # or: cargo run --release -p echlub-analysis-cli --
echlub-analyze <command> FILE... [options]
```

| Command | What it gives |
|---|---|
| `info` | length, sample rate, channels, peak, RMS, crest factor |
| `spectrum` | amplitude spectrum, sine-scaled dB (one file) |
| `peaks` | the tones that stand out, between bins |
| `bands` | octave or fractional-octave band levels (IEC 61260 centres) |
| `spectrogram` | frames × frequency, long format (one file) |
| `pitch` | YIN pitch track |
| `hits` | hits (sudden rises) and their features |
| `loudness` | BS.1770-4 / EBU R128: integrated loudness, loudness range, momentary and short-term maxima, sample and true peak (summary), or the momentary and short-term series (`--view series --hop S`) |
| `stereo` | phase correlation, mid/side levels, width, balance (two-channel files); `--span S [--hop S]` over time, `--points N` for goniometer points |
| `modes` | decaying modes: frequency, decay rate, T60, Q, level, phase, with a consistency spread |
| `pluck` | plucked-string partials, stiffness and tension, hit by hit |

Every command takes `--channel mix|left|right`, `--start S`,
`--duration S` and `--json`; the spectral ones `--window` and `--pad`.
`loudness` and `stereo` read the channels as they are (a mono file is
measured as dual mono, `--mono single` for the literal formula); only
`loudness` takes `--channel`, to measure one channel or the mix.
Run `echlub-analyze` alone for each command's options.

```text
# The modes of a struck object, from 50 ms after the strike, for 2 s:
echlub-analyze modes strike.wav --start 0.05 --duration 2 --min-hz 100

# Third-octave levels of a whole folder:
echlub-analyze bands recordings/*.wav --fraction 3 > bands.csv

# Loudness, range and true peak of a folder of mixes, one table:
echlub-analyze loudness mixes/*.wav > loudness.csv

# Short-term loudness every second, to plot:
echlub-analyze loudness mix.wav --view series --hop 1

# How wide and how correlated, every 2 s, and 2000 goniometer points:
echlub-analyze stereo mix.wav --span 2
echlub-analyze stereo mix.wav --points 2000

# Spoke tension, 290 mm vibrating length, 2.0 mm stainless:
echlub-analyze pluck take.wav --length 0.29 --diameter 0.002
```

Levels are dBFS with a full-scale sine at 0 dB; loudness is in LUFS
(BS.1770 weighting and gates, see the `loudness` module) and true peak in
dBTP. Nothing is calibrated to
sound pressure: that needs a reference recording from a calibrated
microphone.

Licence: MIT OR Apache-2.0.
