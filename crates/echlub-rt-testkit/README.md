# echlub-rt-testkit

```rust
use echlub_rt_testkit::alloc::{self, CountingAlloc};

// Install the counting allocator once per test binary.
#[global_allocator]
static A: CountingAlloc = CountingAlloc;

// A test that says "this code never allocates" must first show that the counter can see.
alloc::positive_control();

let _alone = alloc::exclusive();     // no other counting test runs meanwhile
let mut buffer = vec![0.0f32; 512];  // allocated on the control side: not counted
alloc::watched(|| {
    // The "audio callback": only the watched thread is counted.
    for v in buffer.iter_mut() {
        *v = *v * 0.5 + 0.25;
    }
});
assert_eq!(alloc::count(), 0);
```

A counting allocator for tests of real-time code, with a check that it works, plus a click
metric and a bit-for-bit buffer comparison.

Shared test helpers for the DAW crates' real-time tests; a dev-dependency only, never shipped.

Part of the EchLub DAW's module split; the layering of the crates is described in
[`docs/architecture/daw-module-map.md`](../../docs/architecture/daw-module-map.md).

## What it holds

- `alloc`: a counting global allocator that counts only on watched threads, an exclusive lock per test binary, and `positive_control()`, which proves the counter really counts.
- `click`: the click metric (peak third difference).
- `bits`: bit-for-bit buffer comparison (`to_bits`) that names the first differing index and frame.
- `blocks`: run a processor over a buffer in blocks.

## Depends on

Nothing.

## Must not depend on

Nothing in the workspace at runtime: every user takes it as a dev-dependency.

## Check it

`cargo test -p echlub-rt-testkit` (`tests/alloc.rs` checks the counter itself).
