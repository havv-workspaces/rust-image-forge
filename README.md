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
- Style sheets use the CSS subset above and stay within fixed caps: at most 4000 declarations and 2000 selectors in total, and declarations x elements (each `<use>` copy counts as more elements; `font` counts 14 declarations, `marker` 3) of about 2.5 million. This keeps the attributes the renderer stores to about 200 MiB. Some large exports are refused because of these caps, for example 1000 classes x 2 declarations on 3000 paths, or a 20,000-element map with 200 classes x 3 declarations.
- Renders that pass every check but are still heavy may be interrupted by the app's watchdog.
- In every case the app shows a clear error instead of hanging.

Vietnamese version: [README.vi.md](README.vi.md)
