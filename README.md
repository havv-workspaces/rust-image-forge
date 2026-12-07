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

Vietnamese version: [README.vi.md](README.vi.md)
