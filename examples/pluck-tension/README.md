# Plucked-string tension in the browser

Pluck a spoke (or any steel wire), record it, and read its tension from the
partials. One page, plain HTML and JavaScript over the
[`echlub-analysis-web`](../../crates/echlub-analysis-web) WebAssembly module;
the recording never leaves the browser.

Build the module and serve the folder (any static server; `localhost` counts
as a secure context, which the microphone needs):

```sh
cargo build --release -p echlub-analysis-web --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/echlub_analysis_web.wasm examples/pluck-tension/
cd examples/pluck-tension && python3 -m http.server 8000
# open http://localhost:8000/
```

What it does:

- Records from the microphone with echo cancellation, noise suppression and
  automatic gain turned off (raw samples through an AudioWorklet), or
  decodes a file the browser can read (WAV, M4A, MP3, ...).
- Finds each pluck, reads its pitch (YIN), finds its partials in a
  zero-padded spectrum and fits the stiff-string series
  `f_n = n f0 sqrt(1 + B n^2)` (`echlub_analysis::pluck`).
- Given the vibrating length and the wire (diameter and material, or mass
  per length), shows the tension for pinned and for clamped ends, the naive
  reading from the first partial alone, and the Young's modulus each end
  model implies (a check on the model and the length).
- Draws the waveform with the plucks, each pluck's spectrum with the
  partials and the fitted series, and how far each partial runs sharp.
- Exports the results and the partials as CSV, and the recording as a
  32-bit float WAV (the exact samples analysed).

"Load demo recording" synthesises three 2 mm stainless spokes, 290 mm long,
at 800, 1000 and 1200 N (pinned stiff wires); the page reads them back.
That is a check of the code, not of the method on real spokes: calibrate
against a tension meter before trusting absolute numbers.
