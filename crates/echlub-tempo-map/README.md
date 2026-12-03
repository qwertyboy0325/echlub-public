# echlub-tempo-map

```rust
use echlub_tempo_map::{Quantize, TempoMap};

// 48 kHz, 480 ticks per quarter note, 120 BPM, 4/4.
let mut map = TempoMap::constant(48_000, 480, 120.0, 4, 4);

// Bar 1 (ticks 1920 on) plays at half speed.
map.set_tempo_at(1920, 60.0).unwrap();

// Musical time to audio time, and back.
assert_eq!(map.tick_to_frame(1920.0), 96_000);          // two bars at 120 BPM, a bar is 2 s
assert_eq!(map.tick_to_frame(2400.0), 96_000 + 48_000); // one beat later, now 1 s long
assert_eq!(map.frame_to_tick(144_000), 2400.0);

// Where are the bars? A clip launched at tick 100 starts on the next bar line.
assert_eq!(map.next_boundary(100.0, Quantize::Bar), 1920);
assert_eq!(map.bar_beat(2400.0), (1, 1, 0.0)); // bar 1, beat 1, 0 ticks in (all 0-based)
```

A **tempo map**: the thing every sequencer needs and that is easy to get subtly wrong. It turns
ticks (musical time: "beat 3 of bar 5") into frames (audio time: "sample 1,234,567") and back,
across tempo changes, and knows where bars and beats are across metre changes (4/4, then 7/8).

What it settles, so that you do not have to:

- **No drift from rounding.** Each tempo change is an anchor held as a fractional frame; a
  later tick's frame is computed from the anchor, never from a running sum of rounded frames.
  With one tempo from the start it is exactly `round(tick * frames_per_tick)`.
- **Both directions agree.** `tick_to_frame(frame_to_tick(f)) == f` for every whole frame, across
  tempo steps (tested on a dense grid and around each step).
- **Where blocks split.** `next_change_frame` gives the first frame where the tempo or the metre
  changes, rounded the way `tick_to_frame` rounds, so an audio engine that splits its blocks
  there never reads a half-changed tempo.
- **Odd metres.** Metre changes sit on bar starts; quantize grids never cross a bar line (a half
  note grid in 7/8 stops at the bar).
- **Ticks before the song start**, for a recording whose file begins before bar 1: the `_signed`
  conversions continue the first tempo backwards.
- **An external clock.** `push_segment` lets a shared clock bend the tempo smoothly or jump
  forward, never back.

Not built: tempo ramps (a ramp's frame positions need an integral that has not been proved
sample-exact; approximate one with many small steps).

## Depends on

`echlub-node`, only for the plain `TransportInfo` struct that `TempoMap::transport` fills
(tempo, metre and anchors for one frame, in the form a plugin-shaped node receives them).

## Must not depend on

The engine, files, devices, clocks of the operating system. Platform-neutral: builds for
`wasm32-unknown-unknown`.

## Check it

`cargo test -p echlub-tempo-map`: the unit tests in `src/lib.rs` (a constant map equals the plain
formula; steps move later frames and round-trip; the tempo changes on the frame blocks split at;
metre changes; quantize; the external clock; signed conversions).
