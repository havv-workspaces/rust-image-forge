# image-forge

[![CI](https://github.com/havv-workspaces/rust-image-forge/actions/workflows/ci.yml/badge.svg?branch=dev)](https://github.com/havv-workspaces/rust-image-forge/actions/workflows/ci.yml)

A free, in-browser image converter: a Rust core compiled to WebAssembly, plus a small Cloudflare Worker for anonymous daily counters. Licensed under the MIT licence.

**Images never leave your device. We never store or log IP addresses.**

All decoding, colour management, resizing and encoding run in your browser (WebAssembly). The only server-side code is the counter Worker described below; it receives format names and success flags, never images, file names or sizes.

## Supported formats

Read and write support of the Rust core (`crates/core`), checked by a round-trip test over every pair (11 readable sources x 11 writable targets = 121 pairs).

| Format | Read | Write | Notes |
|---|---|---|---|
| JPEG | yes | yes | |
| PNG | yes | yes | |
| WebP | yes | yes | Core writes lossless WebP; the web app can use the browser encoder for lossy WebP (`prepare`) |
| AVIF | no | yes | Input is decoded by the browser and passed on as pixels (`convertRgba`); output limited to 16 megapixels |
| GIF | yes | yes | Only the first frame of animations |
| BMP | yes | yes | |
| ICO | yes | yes | Output is capped at 256x256 |
| TIFF | yes | yes | |
| TGA | yes | yes | Files without the v2 footer cannot be detected |
| QOI | yes | yes | |
| PNM | yes | yes | |
| SVG | yes | no | Input only; see the SVG limits below |

## Limits

- File size: 50 MB. Image size: 50 megapixels. Both are checked from the header before any pixel buffer is allocated.
- AVIF output: at most 16 megapixels (encoding is slow).
- SVG source: at most 2 MiB. Documents the renderer cannot handle cheaply are refused with a clear error: DTD entities, very deep nesting, reference cycles, heavy `<use>`/marker expansion, style sheets outside the supported CSS subset, duplicate ids and namespaced `id`/`href`. Text is not rendered and external or embedded images are never loaded. Details in "Known limitations (core)" and "SVG limits".
- wasm memory: the module's linear memory is capped at 2 GiB.
- Mobile: browsers may refuse to grow wasm memory far below 2 GiB, especially iOS Safari and low-memory devices. The app then reports "out of memory" and suggests resizing the image. Very large images and AVIF output are best done on a desktop.
- Metadata (EXIF, XMP, GPS, ICC) is always removed; EXIF orientation is applied to the pixels first.

## Architecture

```
  web repo (UI, not in this repo)
     |  downloads the release assets, vendors them
     v
  +-------------------+        +----------------------------+
  | crates/wasm       |        | crates/worker              |
  | wasm-bindgen glue |        | Cloudflare Worker + D1     |
  | (browser package) |        | POST /api/events           |
  +---------+---------+        +-------------+--------------+
            |                                |
            v                                v
  +-------------------+        +----------------------------+
  | crates/core       |        | crates/stats               |
  | probe, decode,    |        | strict parsing and         |
  | colour, resize,   |        | aggregation of events      |
  | encode (pure)     |        | (pure, testable natively)  |
  +-------------------+        +----------------------------+
```

- `crates/core`: the conversion pipeline, no I/O, no `unsafe`.
- `crates/wasm`: thin `wasm-bindgen` layer over `core`; built with `wasm-pack` into the package the browser loads.
- `crates/stats`: validation and aggregation of anonymous counter events.
- `crates/worker`: thin `workers-rs` glue over `stats` and D1.
- The web app lives in a separate repository and consumes the release assets of this one.

## Releases

A GitHub Release `vX.Y.Z` is published from `main` by `.github/workflows/release.yml` when the `[workspace.package]` version has no tag yet. Assets: `image-forge-wasm-vX.Y.Z.tgz` (the `wasm-pack` package), `image-forge-worker-vX.Y.Z.tgz` (`build/` and `migrations/`) and `SHA256SUMS`. The archives are built reproducibly (sorted names, fixed times and owners).

## Known limitations (core)

- Metadata (EXIF, XMP, GPS, ICC) is always stripped; EXIF orientation is applied to the pixels first.
- Embedded RGB ICC profiles are converted to sRGB with `qcms`. LUT-based ICC v4, CMYK and grey profiles (and profiles over 1 MiB) are ignored, so those images are treated as sRGB.
- Animated GIF / PNG / WebP: only the first frame is converted.
- SVG input: `<text>` is not rendered (no fonts are bundled), and external or embedded images (`<image>`) are never loaded. Documents with DTD entities, very deep nesting, reference cycles or heavy `<use>`/marker expansion are refused.
- TGA files without the v2 footer cannot be detected (TGA has no magic bytes); TGA output always carries the footer.
- ICO output is capped at 256x256.
- AVIF output is limited to 16 megapixels (encoding is slow); larger images must be resized first.
- SVG input is limited to 2 MiB; very complex SVGs are refused, and heavy renders are interrupted by the app's watchdog.
- SVG `<style>` sheets must use a simple subset of CSS (type, class, id and attribute selectors, `:first-child`-style pseudo-classes, at most 3 combinators, `@import`, `@font-face` and `@media`, whose rules are ignored as in the renderer); `@keyframes`, `@supports` and anything else is refused rather than ignored. Declaration values may not contain `*`, a `!` other than `!important`, or nested parentheses; non-ASCII text is fine in comments and values (for example `font-family: 'Be Vietnam Pro'`), not in selectors. Inline `style` attributes are not restricted by this grammar.
- SVG input is rasterised at the requested width (default 1024 px) on a canvas of at most 16 megapixels; documents whose filters, painted area, dashes or style sheets would be too expensive to render are refused.

### SVG limits

- SVG files are limited to 2 MiB.
- Style sheets use the CSS subset above, with at most 4000 declarations and 2000 selectors.
- The renderer copies attributes, declaration values and text into every element instance, and every `<use>` copy is one more instance. Memory for this is capped at 200 MiB: about 85 bytes per attribute, plus every declaration value from style sheets and `style` attributes. A `font` shorthand counts as 14 declarations; a `marker` shorthand counts as 3, and its value is copied 3 times. Some large exports are refused because of this cap, for example 1000 classes x 2 declarations on 3000 paths, or a 20,000-element map with 200 classes x 3 declarations.
- `href` and `url(#...)` references are parsed with the renderer's own grammar (an id may end in a tab or a non-breaking space), and every copy they create is counted. Some documents are refused as too complex because the renderer could resolve their links differently: duplicate `id` values, `id` or `href` attributes in a namespace (such as `xml:id` or `s:href`; `xlink:href` is fine), and `url (...)` with whitespace before the parenthesis.
- Text is not rendered. A document is refused when the text inside its `<text>` elements, counting `<use>` and `<tref>` copies, exceeds 2 MiB, or when it has more than 1000 `<tref>` copies.
- Path data is limited to about 5 million vertices, counting `<use>` copies.
- Renders that pass every check but are still heavy may be interrupted by the app's watchdog.
- In every case the app shows a clear error instead of hanging.

## wasm API (`image-forge-wasm`)

Built with `wasm-pack build crates/wasm --target web --release`; TypeScript types are in `pkg/image_forge_wasm.d.ts`.

- `formats(): FormatInfo[]`: `{ name, mime, extension, read, write }` for every format. AVIF is `read: false`: the browser decodes AVIF and passes the pixels to `convertRgba`.
- `probe(bytes): { format, width, height, animated }`: header only, no pixel decode.
- `convert(bytes, options): Uint8Array`
- `prepare(bytes, options): { width, height, rgba }`: RGBA8 sRGB pixels, for encoders the browser provides (lossy WebP through `OffscreenCanvas`).
- `convertRgba(rgba, width, height, options): Uint8Array`: `rgba` must be exactly `width * height * 4` bytes.
- `bytes` and `rgba` must be a `Uint8Array` (or `Uint8ClampedArray`); anything else is `corrupt`. A file over 50 MB is refused before it is copied into wasm memory. `width` and `height` must be integers.
- `options` is a plain object `{ target, quality?, maxWidth?, maxHeight?, background?, svgWidth? }`; `target` is required.
- Errors throw an `Error` whose `message` is a fixed code: `too_large`, `too_many_pixels`, `unknown_format`, `unsupported`, `corrupt`, `encode_failed`, or `bad_options` (the options object has the wrong shape or types). Messages never contain input data.
- Limits are fixed: 50 MB per file, 50 megapixels per image.

### Memory and speed

- The module's linear memory is capped at 2 GiB. A 50-megapixel conversion of a noisy photo to PNG needs about 1.2 GiB (measured in Node: 19,685 pages).
- If a conversion runs out of memory, the call throws a `WebAssembly.RuntimeError` (a trap). Discard that module instance (worker) and start a new one.
- wasm memory never shrinks. An instance that has run a 50-megapixel conversion keeps that memory, and repeated large conversions in the same instance can still trap. The web app replaces a worker after a large job.
- Browsers may refuse to grow memory far below 2 GiB, especially iOS Safari and low-memory devices. This shows up as a `RangeError` or a trap; the app reports "out of memory" and suggests resizing the image.
- AVIF encoding is slow: about 3 seconds per megapixel in one Node measurement on a desktop, so a 16-megapixel AVIF takes about 50 seconds.

## Stats Worker (`image-forge-worker`)

The only server-side code. It counts conversions per format pair and day, nothing else.

- `POST /api/events`: a JSON array of at most 50 `{src, dst, ok}` items, at most 8 KiB, any Content-Type. Answers `204` with an empty body; `400` for a malformed batch, `413` for a body over 8 KiB. All counters are written in one D1 batch; rows older than 7 days are deleted by a daily cron.
- Other methods on `/api/events` (including `HEAD` and `OPTIONS`): `405` with `Allow: POST`. No CORS: the endpoint is same-origin only.
- Every other path, including `/api/events/` and `/API/events` (matching is exact and case-sensitive): `404`.
- Every response has an empty body and the headers `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, `Cache-Control: no-store` and `Content-Security-Policy: default-src 'none'; frame-ancestors 'none'`.

### Deploy

The Worker does not serve static files. The platform serves assets BEFORE the Worker runs, so the UI repo's wrangler config must set `[assets]` with `directory = "dist"`, `run_worker_first = ["/api/*"]` and `not_found_handling = "single-page-application"` (or what the UI repo decides). An assets `binding` is not needed for serving. With this config, ordinary page and asset requests never invoke the Worker and do not count against the Workers free quota of 100,000 requests per day. `wrangler.toml` in this repo is for local development only; the real D1 database id is created by the owner and lives in the deploy config.

### Privacy and operations

- The application never reads or stores the IP address, User-Agent, Referer or Origin. It reads only the request path, the method, `Content-Length` and the body. `clippy.toml` and a source-scan test enforce this.
- Cloudflare's own edge, firewall and analytics logs are outside the application's control.
- Workers observability is off (`[observability] enabled = false`) and the code logs nothing. If the Worker crashes, the SDK's panic hook may write a generic message, without request data, to the owner's live tail (`wrangler tail`).
- The D1 free quota is per account: 100,000 rows written per day. About 2,000 abusive requests (up to 50 rows each) use it up; after that, writes fail silently and the endpoint still answers `204` (counters are best-effort). Add one Cloudflare rate-limiting rule on `POST /api/events` (the free plan allows one rule). Cloudflare enforces it at the edge, not this code.
- Bundle size, measured on 2026-12-08 (`worker-build --release`, worker-build 0.9.0, wasm-opt version 130): `index_bg.wasm` is 236,767 bytes (81,050 with gzip -9), `index.js` is 23,516 bytes (6,111 with gzip -9). The Workers free limit is 3 MB after gzip.

## Development

- Native tests: `cargo test --workspace`
- wasm package: `wasm-pack build crates/wasm --target web --release` (output in `crates/wasm/pkg/`). The wasm build uses SIMD (`simd128`, set in `.cargo/config.toml`), `crates/wasm/build.rs` caps linear memory at 2 GiB (`--max-memory`), and wasm-pack runs `wasm-opt -O3`. A `RUSTFLAGS` or `CARGO_ENCODED_RUSTFLAGS` environment variable replaces the flags in `.cargo/config.toml`: do not set it for wasm builds, or include `-C target-feature=+simd128` in it.
- wasm tests: `wasm-pack test --node --release crates/wasm` (without `--release` the 50-megapixel test is skipped as too slow). The tests only use bytes, so they run under Node.
- JS package tests, after the release build: `node --test crates/wasm/tests/glue.test.mjs`. They also check that the built module has the 2 GiB maximum and was compiled with SIMD.
- Package size, measured on 2026-12-08 (version 0.1.0, Rust 1.100.1, wasm-bindgen 0.2.130, wasm-opt version 130): `image_forge_wasm_bg.wasm` is 3,303,005 bytes, 1,192,118 bytes with gzip (default level).
- Worker, local only (no Cloudflare account needed): `wrangler d1 migrations apply DB --local`, then `wrangler dev --local --port 8787 --test-scheduled` (its build step runs `worker-build --release crates/worker`; output in `crates/worker/build/`), then `node scripts/smoke-worker.mjs http://127.0.0.1:8787`. The smoke script empties the LOCAL `daily_stats` table, checks statuses, headers and exact D1 counts, then runs the cleanup cron. Last run: wrangler 4.171.0, 2026-12-08. worker-build downloads wasm-bindgen, esbuild and wasm-opt unless `WASM_BINDGEN_BIN`, `ESBUILD_BIN` and `WASM_OPT_BIN` point to installed copies.

### Build and test on Windows (no Docker)

Everything runs natively (PowerShell or Git Bash). Prerequisites: Rust 1.100.1 with the `wasm32-unknown-unknown` target (pinned in `rust-toolchain.toml`; rustup installs it on first use), `cargo install --locked wasm-pack --version 0.15.1`, `cargo install --locked worker-build --version 0.9.0`, `cargo install --locked cargo-deny --version 0.22.3` (the versions CI uses), Node.js 22 or newer, and `wrangler` (npm) for the local Worker run. Build output goes to `./target` by default and gets large (a full debug, release and wasm32 set reached about 33 GB before `[profile.dev]` was trimmed to `debug = "line-tables-only"`), so check where it lives: a spinning disk builds slower, a small system drive fills up. You can point `CARGO_TARGET_DIR` at any disk you have room on, for example `CARGO_TARGET_DIR=D:/cargo-target/image-forge`.

Clean up with `make size` (size per profile), `make clean-old` (drops incremental caches and the wasm32 debug profile, which are cheap to rebuild) or `make clean` (removes the whole build directory; the next build compiles everything again). Stop any running build first; the targets refuse to run while `cargo` is active on a platform where they can detect it.

```
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check
wasm-pack build crates/wasm --target web --release
wasm-pack test --node --release crates/wasm
node --test crates/wasm/tests/glue.test.mjs
cargo clippy -p image-forge-worker --target wasm32-unknown-unknown -- -D warnings
worker-build --release crates/worker
node scripts/smoke-worker.mjs http://127.0.0.1:8787   # while `wrangler dev --local` runs, see above
```

Browser tests (Chrome or Edge through a WebDriver) are NOT set up: the wasm tests run under Node only. Whether to add them is an open owner decision, so nothing in this repository claims browser coverage.

### CI

`.github/workflows/ci.yml` runs on every push to `dev` and on pull requests: `check` (format, clippy, tests, `cargo deny`), `wasm` (package build, `wasm-pack test --node`, the JS package tests with the 2 GiB memory maximum and SIMD checks, version check), `worker` (clippy for wasm32, `worker-build`, a bundle-size limit of 2.5 MiB gzip, and the local wrangler smoke test, with no secrets and no login) and `fuzz` (nightly `cargo-fuzz`, 60 seconds each for `probe`, `convert` and `stats_parse_events`; crash inputs are uploaded as an artifact). Releases are not gated on `fuzz`. Workflows use a read-only token, every action is pinned by commit SHA, and Dependabot (weekly, grouped minor and patch updates) keeps the pins, the Cargo dependencies and `fuzz/` current.

## Benchmarks

Quoted from [docs/benchmarks.md](docs/benchmarks.md), which holds the method and the complete tables. These are native (x86-64 Windows, release build) figures from one machine: AMD Ryzen 5 5600X (6 cores, 12 threads), about 32 GiB RAM, Windows 11 Pro 10.0.26300, rustc 1.100.1, commit e3e41ae (working tree with the benchmark and fuzz additions), 2026-12-08. The conversion code is single-threaded. Treat them as orders of magnitude, not guarantees; the browser runs the same code as WebAssembly, which is slower by a roughly constant factor that was not measured for most formats.

| Benchmark | Input | Output | Time (best estimate) |
|---|---|---|---|
| `jpeg_12mp_to_webp` | JPEG 4000x3000 (12 MP) | WebP (lossless) | 146.7 ms |
| `jpeg_12mp_to_jpeg_q80` | JPEG 4000x3000 | JPEG, quality 80 | 394.3 ms |
| `jpeg_12mp_to_png` | JPEG 4000x3000 | PNG | 158.2 ms |
| `png_12mp_resize_to_1600_wide` | PNG 4000x3000 | PNG 1600x1200 | 340.3 ms |
| `probe_12mp_jpeg_header_only` | JPEG 4000x3000 | none (`probe` only) | 565 us |
| `png_4mp_to_avif` | PNG 2000x2000 (4 MP) | AVIF, speed 6, quality 80 | 7.40 s |

Peak heap of one native `convert` call: 99.2 MiB for a 12 MP JPEG to PNG and 396.5 MiB for a 48 MP JPEG to PNG.

## Security

See [SECURITY.md](SECURITY.md) for supported versions and how to report a vulnerability privately through GitHub private vulnerability reporting.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md).

## Licence

MIT, see [LICENSE](LICENSE). Copyright (c) 2026 Vu Van Ha.

Vietnamese version: [README.vi.md](README.vi.md)
