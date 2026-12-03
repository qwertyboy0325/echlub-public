# Pan laws, and what FL Studio's turned out to be

A pan knob turns one signal into a left gain and a right gain. The curve between them is the
**pan law**, and DAWs do not agree on it. Put the same project through two DAWs with the same
fader and pan settings and the levels differ, usually by about 3 dB. This note says what the
common laws are, how to build each, and what we found when we measured one real FL Studio
project against ours.

The laws are in [`echlub-dsp`](../../crates/echlub-dsp) as `PanLaw`; each is a few lines.

## The laws

With `p` the pan from -1 (left) to +1 (right) and `a = (p + 1) * pi / 4`:

| Name in `PanLaw` | Left | Right | Centre, per side | Hard pan, near side | Notes |
| --- | --- | --- | --- | --- | --- |
| `ConstantPower3` (default) | `cos a` | `sin a` | -3.01 dB | 0 dB | Total power stays equal as the pan moves. Hard pan never louder than the fader. |
| `ConstantPower0` | `sqrt(2) cos a` | `sqrt(2) sin a` | 0 dB | +3.01 dB | The same curve, scaled so a centred signal is unchanged. A hard-panned signal is 3 dB louder than the fader. |
| `Linear6` | `(1 - p) / 2` | `(1 + p) / 2` | -6.02 dB | 0 dB | Amplitudes add to 1. Power dips at the centre. |
| `Balance0` | `1 - max(p, 0)` | `1 + min(p, 0)` | 0 dB | 0 dB | Only the far side is turned down. This is what a stereo balance control does. |

Why three decibels keep coming up: two equal, uncorrelated signals add in power, so a mono
signal sent to both sides at -3.01 dB each has the same total power as it had on one side. That
is what "constant power" means, and it is why `cos`/`sin` is the usual shape. Whether the
centre is then put at -3 dB (`ConstantPower3`) or lifted back to 0 dB (`ConstantPower0`) is a
separate choice, and the one DAWs actually disagree on.

## What we measured

We compared one real FL Studio project's own per-track render (every mixer insert exported
separately) with the settings stored in the project file. Three results, each with the size
of the evidence:

1. **The shape is constant power.** One stereo clip panned left by 0.49 had its left and right
   gains fitted separately: the left side was 7.59 dB above the right (17 hits, 7.59 to 7.66 dB).
   Constant power predicts 7.51 dB; a balance law predicts 5.89 dB and a linear -6 dB law
   9.36 dB. Both of those are excluded. This rests on one channel and one sample.
2. **A centred signal is not attenuated relative to the fader.** Across 13 plain stereo clips
   (199 placements), the insert's output gain matched the channel-volume and fader laws with a
   mean error of -0.007 dB (standard deviation 0.024 dB), left and right equal to within
   0.0002 dB. So at its default settings FL passes a centred clip at the fader's gain, which
   is the `ConstantPower0` behaviour, not our default's -3 dB. A centred mono source also
   was not attenuated, within 0.6 dB (one file, resampled, so less certain).
3. **Buses add no gain of their own.** The sum of a bus's member renders equals the bus's
   render except for the bus fader (two buses checked to 0.00 dB, and the master pre-bus to
   -6.49 dB for a fader that reads -6.49 dB). This matches how our group tracks work: unity,
   whatever the pan law.

Together: FL's behaviour is `ConstantPower0`, and importing a project from FL into a
`ConstantPower3` project makes every centred track 3.01 dB quieter unless something adds the
difference back. A per-project law (as far as we know FL, Logic and Pro Tools each offer some version of the
choice) is what makes the two agree without touching any track.

## What is not known

- The absolute level of the near side of a panned clip. The only panned plain clip sat on a
  mixer insert with effects whose state we did not decode, so only the left-to-right ratio is
  trustworthy there.
- Pan on a mixer insert (it was zero throughout), and so whether channel pan and insert pan
  use the same law.
- The pan law of a mono sample away from the centre.
- Which setting the project had. FL's manual describes a per-project choice between a circular
  and a triangular law, circular by default; the shape we measured is consistent with
  circular, but we did not confirm which header field holds the choice. That is an inference.
- Five clips deviated from the fit by 1 to 9 dB and were left out (volume automation or clip
  envelopes are the likely cause; not investigated), and one bus of eight members did not sum
  cleanly from its members.

This is one project on one version of one program. Treat it as a measurement of that project,
not as a specification of FL Studio.

## How to measure a pan law yourself

1. Render a stereo clip alone on a track with no effects, centred, then at a known pan. Export
   both, or the track's own output (a "split tracks" export).
2. Align the renders to the source and fit a gain **per channel** by least squares. Check the
   fit's residual is small (here below 0.003 of the signal's energy) before trusting a number.
3. The left-to-right ratio at one pan tells the shape; the level against the unpanned render
   tells the centre law. Do not read the shape from the level alone when effects are on the
   track: effects can change the level, but a linear, symmetric effect cannot change the ratio.
4. Use a source with energy across the band (noise or a full-range clip) so a filter in the
   path shows up as a frequency-dependent error instead of hiding in an average.
