# echlub-node

```rust
use echlub_node::tap::{AudioDrain, TapPoint, AUDIO};

// A signal tap: the audio thread copies an effect's input and output into rings,
// and the UI reads them, with no way to change what is played.
let point = TapPoint::new();                     // one per insert, shared by the effect and the UI
let serial = point.register();                   // the effect takes a serial when it is created
let mut reader = point.attach(AUDIO).unwrap();   // the UI attaches; storage is allocated here, not on the audio thread

// Audio thread, inside the effect's `process` (no lock, no allocation):
let (l, r) = ([0.1f32, 0.2, 0.3], [0.1f32, 0.2, 0.3]);
if let Some(mut w) = point.writer(serial) {
    if let Some(slot) = w.audio_pre(&l, &r) {
        let (out_l, out_r) = (l.map(|v| v * 2.0), r.map(|v| v * 2.0)); // the "effect": +6 dB
        w.audio_post(slot, &out_l, &out_r, 1_000, true);
    }
}

// UI thread: take what has been copied.
let mut drain = AudioDrain::default();
reader.drain_audio(&mut drain);
assert_eq!(drain.blocks.len(), 1);
assert_eq!(drain.pre[0], l.to_vec());
assert_eq!(drain.post[0][1], 0.4);
```

The node interface every sound source and effect implements (CLAP-shaped: prepare on the control thread, process per block with sorted sample-accurate events), and the recording packet and ring types the audio thread and the recording crate share (`io`).

Part of the EchLub DAW's module split; the layering of the crates is described in
[`docs/architecture/daw-module-map.md`](../../docs/architecture/daw-module-map.md).
The engine that implements and hosts these nodes is not part of this repository; this crate is the contract between the two.

## What it holds

- `Node`, `NodeFactory`, events, parameters, latency reporting.
- `io`: `RecPacket`, `LiveNote`, `MidiRec`, `InputRun`, `RecTap` / `RecTapReader` and `rec_tap`: the types the engine and the recording code share, so that neither depends on the other.

## Depends on

`rtrb`.

## Must not depend on

The engine, recording, files, devices, UI. Platform-neutral: builds for `wasm32-unknown-unknown`.

## Check it

`cargo test -p echlub-node` (`tests/io.rs`: pushing into the ring never allocates, with a positive control).
