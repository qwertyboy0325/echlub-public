# echlub-analysis-web

[`echlub-analysis`](../echlub-analysis) as a WebAssembly module for plain
JavaScript, without bindgen: a C API over the module's memory.

| Export | What it does |
| --- | --- |
| `web_alloc(len)`, `web_free(ptr, len)` | A buffer for the page to fill with mono `f32` samples. |
| `pluck_analyse(ptr, len, rate, max_partials, skip_ms, max_ms)` | Every pluck in the samples; returns the length of the JSON result. |
| `pluck_json_ptr()` | Where that JSON is (UTF-8), until the next call. |
| `pluck_mass_per_length`, `pluck_tension`, `pluck_ideal_tension`, `pluck_implied_youngs_modulus` | `echlub_analysis::string`, so the page can change the wire without analysing again. |

The JSON format is documented on `json` in `src/lib.rs`. The page that uses
it is [`examples/pluck-tension`](../../examples/pluck-tension).

```sh
cargo build --release -p echlub-analysis-web --target wasm32-unknown-unknown
```

Licence: MIT OR Apache-2.0.
