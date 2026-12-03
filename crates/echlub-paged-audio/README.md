# echlub-paged-audio

```rust
use echlub_paged_audio::{Page, PagedAudio, RenderEpoch, RetireList};

// A mono source of 10 frames, kept in pages of 4 frames.
let table = PagedAudio::new(1, 10, 4);
let epoch = RenderEpoch::new();      // the audio thread bumps it at the start of every render call
let mut retire = RetireList::new();  // the loader's: pages taken out, waiting to be freed

// Loader (not the audio thread): build page 0, then publish it.
table.install(0, Page::new(vec![0.5; 4]), &mut retire, &epoch).unwrap();

// Audio thread: one atomic load. A page that is not there is silence plus a count.
assert_eq!(table.page(0).unwrap().samples()[0], 0.5);
assert!(table.page(1).is_none());
table.note_misses(4);
assert_eq!(table.take_misses(), 4);

// Loader: evict. The page is not freed yet, because a render call may still be reading it.
table.evict(0, &mut retire, &epoch);
assert_eq!(retire.collect(&epoch), 0);
epoch.bump();
epoch.bump();                        // two render calls have begun since
assert_eq!(retire.collect(&epoch), 1); // now no call can hold it: it is freed here, on the loader's thread
```

Audio that does not fit in memory, or has not arrived yet, read by a real-time thread that must
never lock, wait, allocate or free. The part of a recording near the playhead is resident in
**pages**; the rest is not. The real-time reader asks for a page with one atomic load and gets
the page or `None` (play silence, count the miss). A separate loader thread installs and evicts
pages. The one hard problem is when an evicted page may be freed: not while a render call that
already took its pointer is still running. Here that is answered with a counter the render
thread bumps once per call, and a list that frees a page two bumps after it was evicted. No
lock, no reference counting on the audio thread, and the free happens on the loader.

If you only need one of these, they are separate modules:

| You want to | Use |
| --- | --- |
| hold pages and read them from a real-time thread | `PagedAudio`, `Page`, `RenderEpoch`, `RetireList` (`table`) |
| decide which pages to load around the playhead, loops and slip included | `plan`, `PlanClip`, `PlanWindow` (`plan`) |
| describe where the raw bytes of a page come from (a whole file, or chunks that arrive and go) | `PcmSource`, `ChunkSet` (`source`) |

The decoding of a file into pages (WAV, resampling to the engine's rate) is not in this crate;
it is in a host. This crate holds what any such host needs.

## The one rule the types cannot check

The `RenderEpoch` you pass to `evict` and `collect` must be the very counter that the render
thread bumps at the start of each call. A different counter, or a render thread that forgets to
bump, frees pages too early or never. There is one render thread per table.

## Depends on

Nothing (`std` only).

## Must not depend on

Files, devices, threads of its own, the engine. Platform-neutral: builds for `wasm32-unknown-unknown`.

## Check it

`cargo test -p echlub-paged-audio`:

- `tests/threads.rs`: a reader thread against a loader that installs, evicts and collects
  without pause. Freed memory is overwritten, so a read of a freed page shows as garbage.
- `tests/interleavings.rs`: every interleaving of three render calls and a seven-step loader
  script, run one after the other on the real types, with a check that no page is read after it
  was freed, plus a control (a loader that frees too early) that the same check must catch.
  It also checks that a page is freed exactly two epochs after it was retired, not before.
- The planner's and the sources' unit tests are in the modules.

These are not a proof: `loom` (which explores memory orderings too) was not available, so the
orderings (`Acquire`/`Release`) are argued in the comments of `src/table.rs` and exercised by
the thread test, not model-checked.
