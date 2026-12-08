# image-forge

A free, in-browser image converter: a Rust core compiled to WebAssembly, plus a small Cloudflare Worker for anonymous daily counters.

Work in progress.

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

## Development

- Native tests: `cargo test --workspace`
- wasm package: `wasm-pack build crates/wasm --target web --release` (output in `crates/wasm/pkg/`). The wasm build uses SIMD (`simd128`, set in `.cargo/config.toml`), `crates/wasm/build.rs` caps linear memory at 2 GiB (`--max-memory`), and wasm-pack runs `wasm-opt -O3`. A `RUSTFLAGS` or `CARGO_ENCODED_RUSTFLAGS` environment variable replaces the flags in `.cargo/config.toml`: do not set it for wasm builds, or include `-C target-feature=+simd128` in it.
- wasm tests: `wasm-pack test --node --release crates/wasm` (without `--release` the 50-megapixel test is skipped as too slow). The tests only use bytes, so they run under Node.
- JS package tests, after the release build: `node --test crates/wasm/tests/glue.test.mjs`. They also check that the built module has the 2 GiB maximum and was compiled with SIMD.
- Package size, measured on 2026-12-08 (version 0.1.0, Rust 1.100.1, wasm-bindgen 0.2.130, wasm-opt version 130): `image_forge_wasm_bg.wasm` is 3,303,005 bytes, 1,192,118 bytes with gzip (default level).

Vietnamese version: [README.vi.md](README.vi.md)
