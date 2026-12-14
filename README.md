# EchLub: real-time audio building blocks

Ten Rust crates: seven from the engine of a native digital audio workstation, and an analysis
library for recorded sound with its command-line tool and a WebAssembly build. Plus two runnable
browser examples, notes on things that audio code often gets wrong, and the architecture and
evidence documents that explain how the engine crates are tested.

繁體中文簡介：這是 EchLub 音訊引擎的一個公開子集，共十個 Rust crate。七個來自引擎：
即時音訊的測試工具（計數式配置器與 click 指標）、macOS 即時執行緒、音訊檔案
（含自行實作的 FLAC 編碼器與當機後可修復的 WAV 錄音寫入器）、節點介面、跨平台
結果一致的 DSP 基礎函式（含四種 pan law）、分頁音訊（即時執行緒讀取、載入執行緒寫入，
不使用鎖），以及 tempo map（tick 與取樣點互換）。另外三個是錄音分析：分析函式庫
（頻譜、響度與立體聲、模態分析、音高、敲擊偵測、弦的張力）、它的命令列工具，
以及給網頁用的 WebAssembly 版本。另有兩個瀏覽器範例（不需要 SharedArrayBuffer 的
AudioWorklet，以及撥弦張力網頁）和說明文件。文件與程式碼以英文為主。

## Start here: the problem you have

| If you are stuck on... | Read |
| --- | --- |
| A real-time audio function must never allocate, and you want a test that proves it | [`echlub-rt-testkit`](crates/echlub-rt-testkit) |
| The audio thread reads a buffer that another thread loads and frees, with no locks | [`echlub-paged-audio`](crates/echlub-paged-audio) |
| Converting between ticks and sample frames across tempo changes; bars, beats, quantize | [`echlub-tempo-map`](crates/echlub-tempo-map) |
| Your mix is 3 dB louder or quieter in another program (pan law) | [`docs/guides/pan-laws.md`](docs/guides/pan-laws.md), `PanLaw` in [`echlub-dsp`](crates/echlub-dsp) |
| Browser audio glitches when the page is busy, and you cannot use SharedArrayBuffer | [`examples/audioworklet-worker-pull`](examples/audioworklet-worker-pull), [`docs/guides/audioworklet-from-a-worker.md`](docs/guides/audioworklet-from-a-worker.md) |
| Writing WAV or FLAC with no dependencies, or recovering a recording after a crash | [`echlub-audiofile`](crates/echlub-audiofile) |
| The same project renders differently on two machines | [`docs/architecture/daw-cross-platform-identity.md`](docs/architecture/daw-cross-platform-identity.md), `math` in [`echlub-dsp`](crates/echlub-dsp) |
| Letting a UI watch an effect's signal without any way to change the sound | `tap` in [`echlub-node`](crates/echlub-node) |
| Real-time threads and workgroups on macOS | [`echlub-rt-thread`](crates/echlub-rt-thread) |
| Measuring a recording: spectrum, peaks, octave bands, loudness (LUFS, true peak), stereo width and correlation, the modes of something struck or plucked (frequency, damping), pitch, hits, a string's tension | [`echlub-analysis`](crates/echlub-analysis), command line [`echlub-analysis-cli`](crates/echlub-analysis-cli), browser [`examples/pluck-tension`](examples/pluck-tension) |
| How the engine's claims are tested, and what is not measured | [`docs/architecture/daw-evidence.md`](docs/architecture/daw-evidence.md) |
| How the crates fit together | [`docs/architecture/daw-module-map.md`](docs/architecture/daw-module-map.md) |

The READMEs of the seven engine crates each open with one example that is compiled and run by
`cargo test`.

## What is in here

| Crate | What it is | What is technically interesting |
| --- | --- | --- |
| [`echlub-rt-testkit`](crates/echlub-rt-testkit) | Test helpers for real-time audio code. A dev-dependency only. | A counting global allocator that counts only on threads that ask to be watched, shipped with a positive control (a test that proves the counter can see an allocation, so "zero allocations" cannot pass by accident). A click metric (peak third difference) and a bit-for-bit buffer comparison that names the first differing frame. |
| [`echlub-rt-thread`](crates/echlub-rt-thread) | Real-time threads on macOS: time-constraint policy, joining an audio device's IO workgroup, work intervals, performance-core count. | Direct FFI to Mach, CoreAudio and libdispatch with the ownership of every right stated where it is taken. A module that hands a workgroup's Mach send right to a child process over a bootstrap name and checks the sender of the first message by audit token. |
| [`echlub-audiofile`](crates/echlub-audiofile) | Audio files on plain sample buffers: WAV, AIFF and AIFF-C, and CAF readers, a WAV writer with TPDF dither, a FLAC encoder, and a crash-safe streaming WAV writer with a repair step. | The FLAC encoder is written from scratch (fixed and LPC predictors up to order 12, Rice partitioning, the four stereo modes, CRC-8/16, MD5 in STREAMINFO) and tested for bit-exact round trips against a decoder written in the test module for exactly the subset it emits. The streaming writer rewrites and syncs its header at checkpoints, so a file whose writer died can be repaired to every whole frame that reached the disk. |
| [`echlub-node`](crates/echlub-node) | The interface every sound source and effect implements (shaped after CLAP: preparation on the control thread, sample-accurate sorted events per block, latency and tail reporting), plus the plain types that cross between the audio thread and the rest of a host through lock-free rings. | A "signal tap" that lets a UI observe an effect's input and output without ever being able to change the sound: single-producer single-consumer rings built from atomics, no `unsafe`, no lock, no allocation on the audio thread. |
| [`echlub-dsp`](crates/echlub-dsp) | Decibels, four pan laws (`PanLaw`), a glide that settles exactly, cubic resampling, a radix-2 FFT, and `math`: the transcendental functions every other crate calls. | `math` wraps the pure-Rust `libm` crate so that the same input gives the same bits on x86-64 Linux and on Apple silicon, in release and debug builds, instead of whatever the platform's C library returns. The reasoning and the measurements are in [`docs/architecture/daw-cross-platform-identity.md`](docs/architecture/daw-cross-platform-identity.md). |
| [`echlub-paged-audio`](crates/echlub-paged-audio) | Audio held in pages for a real-time reader: a page table, the list that frees evicted pages, a planner for which pages to load around the playhead, and the byte sources a loader reads from. | The audio thread reads a page with one atomic load and never waits; the only hard question, when an evicted page may be freed, is answered by a counter the render thread bumps once per call (a page is freed two bumps after eviction). Tested by every interleaving of three render calls and a loader's script on the real types, with a control that must catch a premature free, and by two threads that hold pages across a yield while a loader churns them. |
| [`echlub-tempo-map`](crates/echlub-tempo-map) | A tempo and metre map: ticks to frames and back, bars and beats, launch quantization. | Each tempo step is an anchor held as a fractional frame, so no running sum of rounded frames can drift; both directions round-trip on every whole frame, and blocks can be split on exactly the frame where the tempo changes. |
| [`echlub-analysis`](crates/echlub-analysis) | Analysis of recorded sound on plain sample buffers: windows, spectra, peaks, octave bands, spectrograms; BS.1770-4 / EBU R128 loudness with true peak; stereo correlation, mid/side and width; modal analysis; YIN pitch; hit and onset detection; the partials of a ringing tone and a plucked string's tension. | Modal analysis fits each decaying mode (frequency, decay rate, amplitude, phase) by matrix pencil in a narrow band around its peak, so it separates modes closer than the FFT resolves, and reports a spread from fits on three parts of the mode's life. The stiff-string fit is a straight line in `n^2` (`(f_n/n)^2 = f0^2 + f0^2 B n^2`), each partial predicted from those already found, so strongly sharp upper partials are still found. On synthetic stiff-wire plucks the tension comes back within 0.2 %; real strings have not been measured yet. |
| [`echlub-analysis-cli`](crates/echlub-analysis-cli) | `echlub-analyze`: every analysis on WAV, AIFF or CAF files, one CSV or JSON table out. | Several files give one table with a `file` column, so a batch is one command and opens straight in a spreadsheet. |
| [`echlub-analysis-web`](crates/echlub-analysis-web) | The plucked-string analysis as a WebAssembly module for plain JavaScript, used by [`examples/pluck-tension`](examples/pluck-tension). | A C API over the module's memory, without bindgen. |

Every crate has its own README with what it holds and how to check it.

## Documents

- [`docs/architecture/daw-evidence.md`](docs/architecture/daw-evidence.md): each claim the engine
  makes, the test or bench that checks it, the method, the measured result with its conditions
  and what is not measured. Section 4 describes the testing methods in general terms (a counting
  allocator with a positive control, bit-exact comparison, a click metric with a hard-cut
  control); they apply to any real-time audio code.
- [`docs/architecture/daw-engine.md`](docs/architecture/daw-engine.md): the structure and invariants
  of the engine these crates belong to, described by what it guarantees and how that is tested.
- [`docs/architecture/daw-cross-platform-identity.md`](docs/architecture/daw-cross-platform-identity.md):
  why the same project rendered differently on two platforms, and what was done about it.
- [`docs/architecture/daw-module-map.md`](docs/architecture/daw-module-map.md): how the crates are
  layered.
- [`docs/guides/pan-laws.md`](docs/guides/pan-laws.md): the four pan laws `echlub-dsp` offers, and
  what one real FL Studio project turned out to use, with the evidence and what is not known.
- [`docs/guides/audioworklet-from-a-worker.md`](docs/guides/audioworklet-from-a-worker.md): feeding an
  AudioWorklet from a Worker over a `MessagePort`, with no `SharedArrayBuffer` (for hosts that cannot
  send the headers it needs). The runnable example is in
  [`examples/audioworklet-worker-pull`](examples/audioworklet-worker-pull).

The engine itself, the synthesizer, the effects and the application are **not** in this
repository, so most tests and measurements that the evidence document cites cannot be run from
here; the document marks the paths it cites. Treat its figures as the author's measurements on
the author's machines, not as something this repository reproduces. No latency claim is made.

## Try it in a browser

The application these crates come from also runs as a WebAssembly build. The link is in this
repository's About box (the website field at the top right of the GitHub page).

It opens with a demo song. You can play it, change sounds and effects, write notes, and save
or open projects in the page. It has been checked in desktop Chrome; Safari and phones have not
been verified. The source of that build is not in this repository.

## Build and test

The toolchain is pinned in `rust-toolchain.toml` (Rust 1.96.0; `rustup` installs it on first use).

```sh
cargo build --all-targets
cargo test --release
```

Use `--release` for tests: a few of them run millions of math calls and are very slow in debug
builds. The browser example has a Node check (`node examples/audioworklet-worker-pull/check.mjs`; no
browser needed). Two tests in `echlub-audiofile` are `#[ignore]`d because they need external tools
(`ffmpeg`, macOS `afconvert`) or a user-supplied file; they are described in that crate's README.

Platform notes:

- `echlub-rt-thread` only does something on macOS (macOS 12 or later for work intervals). On
  every other platform it compiles to stubs: its functions report "not available" and the tests
  assert exactly that. The macOS paths are therefore only exercised by running the tests on a Mac.
- `echlub-audiofile`, `echlub-node`, `echlub-dsp`, `echlub-paged-audio`, `echlub-tempo-map`,
  `echlub-analysis` and `echlub-rt-testkit` use no platform-specific code and are intended to
  build for `wasm32-unknown-unknown`. `echlub-analysis-web` is built only for that target.
- Development and the figures in the documents come from Apple silicon Macs and one x86-64 Linux
  machine. Windows has not been tried.
- `.github/workflows/ci.yml` builds and tests on Linux.

## Notes

- This repository is a subset exported from a private monorepo by a script that copies a fixed
  list of files and checks the result; it has no history of its own beyond the exports. Issues are
  welcome, but a pull request may be applied by making the same change in the monorepo and
  exporting again, so it may not be merged as submitted.
- The code was written with AI assistance, under the author's direction and review.
- Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT)
  at your option.
