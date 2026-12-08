# Benchmarks and memory figures

These are the only performance and memory numbers the README may quote. All of them are
**native** (x86-64 Windows, release build). The browser runs the same Rust code compiled
to WebAssembly, which is slower by a roughly constant factor (see "WebAssembly" below).

## Machine

| | |
|---|---|
| CPU | AMD Ryzen 5 5600X 6-Core Processor (6 cores, 12 threads) |
| RAM | 34,285,338,624 bytes (about 32 GiB) |
| OS | Microsoft Windows 11 Pro, 10.0.26300 |
| Rust | rustc 1.100.1 (20ddd0171 2026-11-25), stable |
| Commit | e3e41ae (working tree with the Task 7 benchmark and fuzz additions) |
| Date | 2026-12-08 |

The conversion code is single-threaded. rav1e is built without threading and without
assembly, so the AVIF number is a portable-code number.

## Timings

Command (from the repository root):

```
cargo bench -p image-forge-core --bench convert
```

Criterion 0.7, 10 samples per benchmark, 5 s measurement window (10 s for AVIF). Inputs
are generated inside the benchmark: deterministic noisy gradients (a gradient plus
xorshift noise), a JPEG at quality 85 or a PNG. Output is the whole `convert` call:
probe, decode, orientation, colour management, resize, encode. Times are
`[low estimate, best estimate, high estimate]` of the mean.

| Benchmark | Input | Output | Time (best estimate) | Range |
|---|---|---|---|---|
| `jpeg_12mp_to_webp` | JPEG 4000x3000 (12 MP) | WebP (lossless) | 146.7 ms | 145.0 - 150.0 ms |
| `jpeg_12mp_to_jpeg_q80` | JPEG 4000x3000 | JPEG, quality 80 | 394.3 ms | 392.1 - 396.6 ms |
| `jpeg_12mp_to_png` | JPEG 4000x3000 | PNG | 158.2 ms | 157.9 - 158.7 ms |
| `png_12mp_resize_to_1600_wide` | PNG 4000x3000 | PNG 1600x1200 (streaming Lanczos3) | 340.3 ms | 339.2 - 341.7 ms |
| `probe_12mp_jpeg_header_only` | JPEG 4000x3000 | none (`probe` only) | 565 us | 556 - 577 us |
| `png_4mp_to_avif` | PNG 2000x2000 (4 MP) | AVIF, speed 6, quality 80 | 7.40 s | 7.34 - 7.48 s |

AVIF is about 1.85 s per megapixel natively here, and is the one slow target. Core
refuses AVIF output above 16 MP.

Criterion warned that the 5 s window was shorter than needed to take 10 samples for the
`jpeg_12mp_to_webp` and `jpeg_12mp_to_png` benchmarks (it took the 10 samples anyway, and
the intervals are narrow). The numbers are single-machine, single-run figures: treat them as orders of magnitude, not as guarantees.

## Peak memory

Counting global allocator (the same helper as `crates/core/tests/pipeline_alloc.rs`),
release build, one `convert` call with default limits, input already in memory.

Command:

```
cargo test --release -p image-forge-core --test pipeline_alloc -- --ignored --nocapture --test-threads=1 measure_
```

| Conversion | Output size | Peak heap | Allocations | Time (single run, not a benchmark) |
|---|---|---|---|---|
| JPEG 4000x3000 (12 MP, 1.0 MiB file) to PNG | 13.4 MiB | 99.2 MiB | 42 | 145 ms |
| JPEG 8000x6000 (48 MP, 4.1 MiB file) to PNG | 53.7 MiB | 396.5 MiB | 44 | 572 ms |
| JPEG 8000x6000 (48 MP) to JPEG | 3.8 MiB | 325.4 MiB | 43 | 1.13 s |

The peak is the decoded RGB8 image, one RGBA8 copy and the encoder output buffer; it
scales with pixel count (about 8.7 bytes per pixel for PNG output, about 7.1 for JPEG). The
48 MP row is the largest the default limits allow (50 MP). The figure counts heap
allocations made by Rust code; it excludes the input bytes held by the caller and, in the
browser, the copies JavaScript makes when passing buffers across the wasm boundary. The
test inputs are smooth gradients, so output sizes (not peak heap, which is set by pixel
counts) differ for real photographs.

## WebAssembly

Nothing above was measured in wasm. The Task 5 review ran a real AVIF encode inside wasm
under Node and reported about 3 s per megapixel (a 16 MP AVIF in about 50 s), from one
run on a desktop (source: `.superpowers/sdd/2026-12-06-image-forge-core/task-5-report.md`,
section on the `crates/wasm/tests` AVIF test). That is roughly 1.6 times the native figure
above, but the two were taken on different runs, so it is only indicative. Other
formats were not timed in wasm.

## Fuzzing

The libFuzzer targets (`fuzz/`) run in CI only. A deterministic mutation smoke test
(`crates/stats/tests/fuzz_smoke.rs`) runs in `cargo test --workspace`; the comments at the
top of that file explain the design.

To run the fuzzers on a Linux machine with nightly Rust and `cargo-fuzz` installed:

```
cargo run --manifest-path fuzz/Cargo.toml --bin seed   # writes fuzz/corpus/<target>/ (git-ignored)
cargo +nightly fuzz run probe              # also: convert, stats_parse_events
```
