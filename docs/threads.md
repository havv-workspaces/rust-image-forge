# AVIF with threads

`image-forge-avif-mt` is the AVIF encoder (`crates/wasm-avif`, feature `threads`) built so that one encode runs on
several Web Workers. Measured gain: about 3.1x with 4 threads (`docs/benchmarks.md`). It is the fifth release asset
and optional: the web app uses it only when the page is cross-origin isolated and the device has more than two
cores, and falls back to `image-forge-avif` (one thread) when anything about it fails.

## How it is built

- Nightly Rust pinned by date in `rust-toolchain-nightly.txt` (`nightly-YYYY-MM-DD`, with `rust-src`), because
  `-Z build-std=std,panic_abort` is needed to rebuild `std` with atomics. The stable build never sees it.
- `RUSTFLAGS="-C target-feature=+simd128,+atomics,+bulk-memory,+mutable-globals"` (this REPLACES
  `.cargo/config.toml`, so simd128 is repeated) and `--features threads`:
  `image-forge-core/threads` turns on `image/rayon` (rav1e threading) and `wasm-bindgen-rayon` (pinned `=1.3.0`,
  feature `no-bundler`: its workers load the package from its own URL) adds `initThreadPool(n)`.
- `crates/wasm-avif/build.rs` links a shared, imported memory (`--shared-memory --import-memory`, 1 GiB maximum)
  and the TLS symbols when the `atomics` target feature is on.
- Full command (the CI job `avif-mt` runs the same):

```
RUSTFLAGS="-C target-feature=+simd128,+atomics,+bulk-memory,+mutable-globals" \
  wasm-pack build crates/wasm-avif --target web --release --out-dir pkg-mt --out-name image_forge_avif_mt \
  -- --features threads -Z build-std=std,panic_abort
node --test crates/wasm-avif/tests/glue-mt.test.mjs
```

## Using it

Call `init()` then `await initThreadPool(n)` once, from a Worker (the main thread must not block on
`Atomics.wait`), then `encodeAvif(rgba, w, h, quality)` as in the single-thread package. Each Worker that does
this owns its own pool and its own 1 GiB-capped memory.

## Bumping the nightly

Change the date in `rust-toolchain-nightly.txt`, run the command above, run `node --test crates/wasm-avif/tests/glue-mt.test.mjs`
and the web repository's `e2e/avif-threads.spec.ts`; keep the new date only if all pass.
