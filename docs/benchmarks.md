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

## WebAssembly in the browser

Measured in a real browser, in wasm, on the machine above (2026-12-10). Command, from the
web repository (`react/apps/image-forge`, needs `vendor/wasm` from `pnpm forge:fetch` or a
local build):

```
node e2e/bench.mjs --runs 5
```

Browser: Microsoft Edge 158.0.4370.61; runs per case: 5 (plus one warm-up); web commit 7d45a7b; 2026-12-10. Inputs are deterministic noisy
gradients (a diagonal gradient plus xorshift noise) generated in the page and encoded to PNG by the
package; each case runs in a fresh page, one warm-up call is discarded, the median of the timed
runs is reported. The conversion is the whole `convert` call (decode, encode) on the page's main
thread; the "browser encoder" rows are `prepare` plus `OffscreenCanvas.convertToBlob`, which is the
path the app uses for lossy WebP. "wasm heap after" is the size of the module's linear memory after
the last run (wasm memory never shrinks, so it is a high-water mark).

| Output | Input | Median | Fastest | Output size | wasm heap after |
|---|---|---|---|---|---|
| JPEG q80 | PNG 1155x866 (1 MP, 2.7 MiB) | 48 ms | 40 ms | 343 KiB | 17 MiB |
| JPEG q80 | PNG 2309x1732 (4 MP, 11.0 MiB) | 160 ms | 158 ms | 1352 KiB | 65 MiB |
| JPEG q80 | PNG 4000x3000 (12 MP, 32.9 MiB) | 564 ms | 562 ms | 4028 KiB | 220 MiB |
| WebP (lossless, wasm) | PNG 1155x866 (1 MP, 2.7 MiB) | 18 ms | 18 ms | 2238 KiB | 17 MiB |
| WebP (lossless, wasm) | PNG 2309x1732 (4 MP, 11.0 MiB) | 71 ms | 71 ms | 8946 KiB | 83 MiB |
| WebP (lossless, wasm) | PNG 4000x3000 (12 MP, 32.9 MiB) | 220 ms | 218 ms | 26844 KiB | 220 MiB |
| WebP q80 (browser encoder) | PNG 1155x866 (1 MP, 2.7 MiB) | 111 ms | 109 ms | 218 KiB | 17 MiB |
| WebP q80 (browser encoder) | PNG 2309x1732 (4 MP, 11.0 MiB) | 424 ms | 421 ms | 852 KiB | 65 MiB |
| WebP q80 (browser encoder) | PNG 4000x3000 (12 MP, 32.9 MiB) | 1254 ms | 1233 ms | 2502 KiB | 220 MiB |
| AVIF q80 (speed 6) | PNG 1155x866 (1 MP, 2.7 MiB) | 3537 ms | 3524 ms | 359 KiB | 52 MiB |
| AVIF q80 (speed 6) | PNG 2309x1732 (4 MP, 11.0 MiB) | 13856 ms | 13804 ms | 1420 KiB | 201 MiB |
| AVIF q80 (speed 6) | PNG 4000x3000 (12 MP, 32.9 MiB) | 41051 ms | 40998 ms | 4236 KiB | 418 MiB |

For AVIF, the 4 MP wasm median (13.9 s) against the native 4 MP benchmark above (7.40 s) is a
factor of about 1.9 (different input images, one machine). Everything else was timed in wasm
only here, so no native-to-wasm factor is claimed for it. The older indication above (about 3 s
per megapixel, taken under Node) is superseded by this table: the AVIF rows are about 3.5 s per
megapixel in the browser.

## AVIF with threads (browser)

Same machine and method as the browser table above (Microsoft Edge 158, 12 logical cores, a worker as in the app,
the first call is a warm-up, `e2e/bench-avif-mt.mjs` in the web repository), 2026-12-10. Both packages encode the
same RGBA pixels at quality 80, speed 6: `image-forge-avif` (one thread) and `image-forge-avif-mt` (rav1e over a
rayon pool of Web Workers on one shared wasm memory). Two runs per case up to 4 MP, one run at 12 MP.

| Threads | PNG 1155x866 (1 MP) | PNG 2309x1732 (4 MP) | PNG 4000x3000 (12 MP) |
|---|---|---|---|
| 1 (stable package) | 3826 ms | 14811 ms | 46069 ms |
| 2 | 2151 ms (1.8x) | 8038 ms (1.8x) | not measured |
| 4 | 1229 ms (3.1x) | 4821 ms (3.1x) | 14705 ms (3.1x) |
| 8 | 910 ms (4.2x) | 3632 ms (4.1x) | not measured |

The output size stays within 0.4 % of the single-thread file (rav1e splits the frame into tiles, so the bytes
differ slightly). Wasm heap after the 12 MP run: 554 MiB with 4 threads against 385 MiB with one, under the 1 GiB
maximum. The package needs a cross-origin-isolated page; see `docs/threads.md`.

## On-device AI (browser)

Measured 2026-12-10 in Microsoft Edge 158 on the same machine as above (NVIDIA GPU, 12 logical cores), the real pinned
models (`models.lock` in the web repository), onnxruntime-web 1.31.1, a cross-origin-isolated page, wasm with 4 threads,
warm runs (the first run adds shader compilation, about 0.1 to 1 s once). The model run only: decoding, mask
compositing and PNG encoding are not included here.

| Job | Input to the model | WebGPU | wasm (CPU) |
|---|---|---|---|
| Remove background (IS-Net general use) | one 1024x1024 tensor, whatever the picture size | 210 ms | 3.0 s |
| Upscale (realesr-general-x4v3), one interior tile | 288x288 px (a 256 px core plus 16 px padding each side) | 70 ms | 2.2 s |

An upscale runs one such tile per 256x256 px of the input, so the model time is roughly 15 tiles per input megapixel:
about 1.1 s per megapixel on WebGPU and about 34 s per megapixel on the CPU fallback (edge tiles are smaller, so a real
picture is a little faster). A 1 MP picture at 4x (a 16 MP result, the limit) is therefore about 1 s on a GPU and half
a minute on the CPU path, which the 300 s job limit allows.

## ZIP of many outputs (web repository, Node)

Measured under Node (not in a browser), 2026-12-10, same machine, with the web repository's
`src/lib/zip.ts`: 20 inputs of 20 MiB (400 MiB in total, already in memory) packed into a ZIP.
The figure is the extra resident set above the inputs, sampled every millisecond from a second
thread; three runs each, in order.

| Method | Extra memory at peak (3 runs) |
|---|---|
| `zipFiles` (builds the archive in memory, then a Blob) | 756, 373, 352 MiB |
| `zipToFile` (streams to a file chosen by the user, one entry at a time) | 7, 6, 6 MiB |

The browser numbers were not measured; the streaming writer is used only where the File System
Access save picker exists (Chromium). Elsewhere the in-memory path with its 1.5 GiB cap is unchanged.

## Package sizes (WebAssembly)

Release builds with `wasm-pack build --target web --release`, 2026-12-10, `wasm-opt -O3` (main and AVIF) on the
machine above. gzip is `gzip -9` of the `.wasm` file (what the browser downloads before HTTP compression).

| Package | Raw | gzip |
|---|---|---|
| Main, before the split (AVIF encoder inside) | 3,381,353 bytes | 1,222,930 bytes |
| Main, after the split (built without `avif-encode`) | 2,203,610 bytes | 828,742 bytes |
| `image-forge-avif` (loaded only for AVIF output) | 1,516,282 bytes | 524,215 bytes |

The main package shrinks by 34.8 % raw and 32.2 % gzip, so every conversion that is not AVIF loads about
390 KB less. AVIF output now needs one more download (524 KB gzip) the first time it is used in a session.

## 16-bit images (planned buffers, not a measurement)

A 16-bit PNG or TIFF without an ICC profile is processed at 16 bits (`crates/core/src/wide.rs`). The code
plans 24 bytes per pixel (decode peak, a working or resized copy, and room for the encoder output): 1000 x 1000 is
24,000,000 bytes and a 50 MP image (the converter's limit) is 1,200,000,000 bytes. The path is refused (the ordinary 8-bit path is
used) above 1,342,177,280 bytes (1.25 GiB), under the browser package's 2 GiB memory cap. These are the
planned sizes from `planned_bytes`; peak memory was not measured here.

## Moving scene backgrounds (web UI, main thread)

The web UI draws a small moving layer behind the page (`react/apps/image-forge`, `src/theme/motion/`). One canvas,
at most 30 frames a second (15 while a conversion or an AI job runs), stopped while the tab is hidden, under reduced
motion and under Save-Data. Measured with `scripts/motion-bench.mjs` (Edge, 1440 x 900, CDP `TaskDuration` of the
main thread over 5 s with the motion running, minus 5 s with it stopped, divided by the frames drawn; GPU compositing
is not included):

| Scene | Frames per second | Main thread per frame | Main thread per second (stopped / moving) |
|---|---|---|---|
| Notebook | 30.2 | 0.25 ms | 0.2 ms / 7.8 ms |
| Workshop | 30.2 | 0.32 ms | 0.2 ms / 9.9 ms |
| Starry night | 30.2 | 0.23 ms | 0.2 ms / 7.2 ms |
| Terminal | 30.2 | 0.29 ms | 0.2 ms / 9.1 ms |

The budget is 2 ms per frame. Each scene's code is its own lazy chunk of 0.6 to 0.8 KB gzip (limit 8 KB,
`scripts/chunk-size.mjs`). One run on one laptop (2026-12-11): read the numbers as an order of magnitude.

## Fuzzing

The libFuzzer targets (`fuzz/`) run in CI only. A deterministic mutation smoke test
(`crates/stats/tests/fuzz_smoke.rs`) runs in `cargo test --workspace`; the comments at the
top of that file explain the design.

To run the fuzzers on a Linux machine with nightly Rust and `cargo-fuzz` installed:

```
cargo run --manifest-path fuzz/Cargo.toml --bin seed   # writes fuzz/corpus/<target>/ (git-ignored)
cargo +nightly fuzz run probe              # also: convert, stats_parse_events
```
