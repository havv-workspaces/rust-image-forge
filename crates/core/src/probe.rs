//! Format sniffing and header-only probing with size/pixel limits.
//!
//! Everything here works on untrusted bytes without decoding pixels. Every index is
//! bounds-checked (`get`, checked/saturating arithmetic) so malformed input yields an
//! error, never a panic, and no allocation is proportional to a size the input claims.

use std::io::Cursor;

use crate::{ForgeError, Format};

/// Input limits, checked before any decode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_bytes: u64,
    pub max_pixels: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_bytes: 52_428_800,
            max_pixels: 50_000_000,
        }
    }
}

/// Result of a successful probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Probe {
    pub format: Format,
    pub width: u32,
    pub height: u32,
    /// More than one frame (GIF / APNG / animated WebP). Only the first frame is converted.
    pub animated: bool,
}

const SVG_SNIFF_WINDOW: usize = 1024;
const DECODER_MAX_ALLOC: u64 = 16 << 20;
const SVG_MAX_ROOT_TAG: usize = 64 * 1024;
const ICO_MAX_ENTRIES: usize = 256;
const ICO_MAX_SIDE: u32 = 65_535;
const BMFF_MAX_DEPTH: u8 = 6;
const BMFF_MAX_BOXES: u32 = 4096;
const AVIF_MAX_COMPAT_BRANDS: usize = 32;

pub(crate) fn be32(b: &[u8], o: usize) -> Option<u32> {
    let end = o.checked_add(4)?;
    Some(u32::from_be_bytes(b.get(o..end)?.try_into().ok()?))
}

pub(crate) fn le32(b: &[u8], o: usize) -> Option<u32> {
    let end = o.checked_add(4)?;
    Some(u32::from_le_bytes(b.get(o..end)?.try_into().ok()?))
}

/// Detect the format from magic bytes only (never from a file name).
///
/// TGA has no leading magic, so it is only recognised by the optional v2 footer
/// (`TRUEVISION-XFILE.\0`); headerless v1 TGA files are reported as unknown.
pub fn sniff(bytes: &[u8]) -> Option<Format> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(Format::Png);
    }
    if bytes.starts_with(b"\xFF\xD8\xFF") {
        return Some(Format::Jpeg);
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some(Format::Gif);
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return Some(Format::WebP);
    }
    if is_avif(bytes) {
        return Some(Format::Avif);
    }
    if bytes.starts_with(b"BM") {
        return Some(Format::Bmp);
    }
    if bytes.starts_with(b"\0\0\x01\0") && bytes.get(4..6).is_some_and(|c| c != [0, 0]) {
        return Some(Format::Ico);
    }
    if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        return Some(Format::Tiff);
    }
    if bytes.starts_with(b"qoif") {
        return Some(Format::Qoi);
    }
    if let [b'P', b'1'..=b'7', b' ' | b'\t' | b'\n' | b'\r', ..] = bytes {
        return Some(Format::Pnm);
    }
    if is_svg(bytes) {
        return Some(Format::Svg);
    }
    if bytes.len() >= 26 && bytes.ends_with(b"TRUEVISION-XFILE.\0") {
        return Some(Format::Tga);
    }
    None
}

fn is_avif(b: &[u8]) -> bool {
    if b.get(4..8) != Some(b"ftyp") {
        return false;
    }
    let is_brand = |s: Option<&[u8]>| matches!(s, Some(b"avif" | b"avis"));
    if is_brand(b.get(8..12)) {
        return true;
    }
    // compatible brands: from offset 16 up to the end of the ftyp box
    let end = be32(b, 0).map_or(0, |n| n as usize).min(b.len());
    (16..end)
        .step_by(4)
        .take(AVIF_MAX_COMPAT_BRANDS)
        .any(|o| o.checked_add(4).is_some_and(|e| is_brand(b.get(o..e))))
}

fn is_svg(bytes: &[u8]) -> bool {
    let b = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let window = b.get(..SVG_SNIFF_WINDOW).unwrap_or(b);
    let trimmed = window.trim_ascii_start();
    trimmed.first() == Some(&b'<') && window.windows(4).any(|w| w == b"<svg")
}

/// Corrupt error with a FIXED message. Decoder-provided text is never forwarded, because
/// it can echo input content (entity names, header lines) which must not leak.
pub(crate) fn corrupt(msg: &'static str) -> ForgeError {
    ForgeError::Corrupt(msg)
}

/// Validate size limits and read dimensions from the header without decoding pixels.
///
/// Known limits of this gate:
/// - TGA v1 files have no magic bytes and are reported as `UnknownFormat` (only v2 files
///   with the `TRUEVISION-XFILE` footer are detected).
/// - The header read has a 16 MiB cumulative allocation budget, so a PNG with very large
///   metadata chunks (for example a huge `iCCP`) can yield `Corrupt("png exceeds decoder limits")`.
/// - For SVG the probe reports the document's intrinsic size (usvg size rules; em/ex fixed
///   at 16/8 px). The converter rasterises at a caller-chosen width and MUST re-check the
///   resulting canvas against `Limits::max_pixels` itself.
/// - SVG size comes from the root `<svg>` tag only; the body is never parsed here, so the
///   converter must bound `<use>` count and referenced-subtree size itself.
pub fn probe(bytes: &[u8], limits: &Limits) -> Result<Probe, ForgeError> {
    let len = bytes.len() as u64;
    if len > limits.max_bytes {
        return Err(ForgeError::TooLarge { bytes: len });
    }
    let format = sniff(bytes).ok_or(ForgeError::UnknownFormat)?;
    // The PNG decoder rejects absurd claimed sizes with a generic memory-limit error; the
    // IHDR is trivial and safe to read here so those inputs get the precise error.
    if format == Format::Png
        && let Some((w, h)) = png_ihdr_dims(bytes)
    {
        let pixels = u64::from(w) * u64::from(h);
        if pixels > limits.max_pixels {
            return Err(ForgeError::TooManyPixels { pixels });
        }
    }
    let (width, height) = match format {
        Format::Svg => svg_dims(bytes)?,
        Format::Avif => avif_dims(bytes)?,
        Format::Ico => ico_dims(bytes)?,
        _ => header_dims(bytes, format)?,
    };
    if width == 0 || height == 0 {
        return Err(corrupt("image has a zero dimension"));
    }
    let pixels = u64::from(width) * u64::from(height);
    if pixels > limits.max_pixels {
        return Err(ForgeError::TooManyPixels { pixels });
    }
    Ok(Probe {
        format,
        width,
        height,
        animated: is_animated(bytes, format),
    })
}

pub(crate) fn png_ihdr_dims(b: &[u8]) -> Option<(u32, u32)> {
    if b.get(12..16)? != b"IHDR" {
        return None;
    }
    Some((be32(b, 16)?, be32(b, 20)?))
}

fn header_dims(bytes: &[u8], format: Format) -> Result<(u32, u32), ForgeError> {
    let fmt = match format {
        Format::Png => image::ImageFormat::Png,
        Format::Jpeg => image::ImageFormat::Jpeg,
        Format::Gif => image::ImageFormat::Gif,
        Format::WebP => image::ImageFormat::WebP,
        Format::Bmp => image::ImageFormat::Bmp,
        Format::Tiff => image::ImageFormat::Tiff,
        Format::Tga => image::ImageFormat::Tga,
        Format::Qoi => image::ImageFormat::Qoi,
        Format::Pnm => image::ImageFormat::Pnm,
        Format::Avif | Format::Svg | Format::Ico => {
            return Err(ForgeError::Unsupported {
                format,
                write: false,
            });
        }
    };
    // Small allocation budget: the PNG decoder inflates `iCCP` during header read, bounded
    // by this limit (the default is 512 MiB). Later decode tasks must set limits too.
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), fmt);
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(DECODER_MAX_ALLOC);
    reader.limits(limits);
    reader.into_dimensions().map_err(|e| match e {
        image::ImageError::Limits(_) => corrupt(match format {
            Format::Png => "png exceeds decoder limits",
            Format::Jpeg => "jpeg exceeds decoder limits",
            _ => "image exceeds decoder limits",
        }),
        _ => corrupt(match format {
            Format::Png => "png header invalid",
            Format::Jpeg => "jpeg header invalid",
            Format::Gif => "gif header invalid",
            Format::WebP => "webp header invalid",
            Format::Bmp => "bmp header invalid",
            Format::Tiff => "tiff header invalid",
            Format::Tga => "tga header invalid",
            Format::Qoi => "qoi header invalid",
            Format::Pnm => "pnm header invalid",
            _ => "image header invalid",
        }),
    })
}

/// Skip past `end` starting at `from`; `None` when absent (input ends).
pub(crate) fn skip_to(b: &[u8], from: usize, end: &[u8]) -> Option<usize> {
    let rest = b.get(from..)?;
    let at = rest.windows(end.len()).position(|w| w == end)?;
    from.checked_add(at)?.checked_add(end.len())
}

/// Index just past the `>` closing a start tag (quote-aware), and whether it self-closes.
pub(crate) fn skip_tag(b: &[u8], mut i: usize) -> Option<(usize, bool)> {
    let mut quote: Option<u8> = None;
    while let Some(&c) = b.get(i) {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(c),
            (None, b'>') => {
                let selfclose = i.checked_sub(1).and_then(|j| b.get(j)) == Some(&b'/');
                return Some((i + 1, selfclose));
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Skip a `<!DOCTYPE ...>` that has no internal subset; `[` (outside quotes) is refused.
pub(crate) fn skip_doctype(b: &[u8], mut i: usize) -> Result<usize, ForgeError> {
    let mut quote: Option<u8> = None;
    while let Some(&c) = b.get(i) {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(c),
            (None, b'[') => return Err(corrupt("svg DTD not supported")),
            (None, b'>') => return Ok(i + 1),
            _ => {}
        }
        i += 1;
    }
    Err(corrupt("svg parse failed"))
}

/// One resolved SVG width/height attribute. Values are `f32` because usvg computes the
/// document size in `f32`; doing the arithmetic in `f64` could under-report it.
enum SvgDim {
    Missing,
    Px(f32),
    /// The attribute's number as usvg uses it: `number as f32 / 100.0`.
    Percent(f32),
}

/// usvg's default `dpi`.
const SVG_DPI: f32 = 96.0;
/// Fixed font size for em/ex (usvg's default is 12, so 16 never under-reports it unless
/// the document sets its own `font-size`).
const SVG_FONT_SIZE: f32 = 16.0;

/// Parse an SVG length like usvg 0.49.0 `resolve_svg_size` / `units::convert_length`, in
/// the same `f32` operation order: unparsable means "missing" (usvg's default 100%);
/// zero/negative or non-finite values are an error. em/ex are approximated as 16/8 px
/// (the CSS `font-size` is NOT consulted, so a document that sets a huge font-size can
/// rasterise larger than reported here; the converter must re-check its canvas).
fn svg_dim(s: Option<&str>) -> Result<SvgDim, ForgeError> {
    use svgtypes::LengthUnit as U;
    let Some(l) = s.and_then(|s| s.parse::<svgtypes::Length>().ok()) else {
        return Ok(SvgDim::Missing);
    };
    if !(l.number.is_finite() && l.number > 0.0) {
        return Err(corrupt("svg has no size"));
    }
    let n = l.number as f32;
    Ok(SvgDim::Px(match l.unit {
        U::None | U::Px => n,
        U::Em => n * SVG_FONT_SIZE,
        U::Ex => n * SVG_FONT_SIZE / 2.0,
        U::In => n * SVG_DPI,
        U::Cm => n * SVG_DPI / 2.54,
        U::Mm => n * SVG_DPI / 25.4,
        U::Pt => n * SVG_DPI / 72.0,
        U::Pc => n * SVG_DPI / 6.0,
        U::Percent => return Ok(SvgDim::Percent(n / 100.0)),
    }))
}

/// The viewBox as usvg 0.49.0 `parse_viewbox` builds it: svgtypes parses it in `f64` and
/// rejects `w <= 0` / `h <= 0`, then tiny-skia-path `NonZeroRect::from_xywh` (checked by the usvg parity tests) casts
/// every number to `f32`, computes `right = w + x` and `bottom = h + y` in `f32` and keeps
/// the box only if all four edges are finite, `left < right`, `top < bottom` and both
/// spans (computed in `f64`) lie strictly inside the `f32` range. Width and height are
/// then `right - left` and `bottom - top` in `f32`. A rejected box counts as absent.
fn svg_view_box(attr: Option<&str>) -> Option<(f32, f32)> {
    let v = attr?.parse::<svgtypes::ViewBox>().ok()?;
    let (left, top) = (v.x as f32, v.y as f32);
    let (right, bottom) = (v.w as f32 + left, v.h as f32 + top);
    let span_ok = |hi: f32, lo: f32| {
        let n = f64::from(hi) - f64::from(lo);
        n > f64::from(f32::MIN) && n < f64::from(f32::MAX)
    };
    let valid = [left, top, right, bottom].iter().all(|e| e.is_finite())
        && left < right
        && top < bottom
        && span_ok(right, left)
        && span_ok(bottom, top);
    valid.then_some((right - left, bottom - top))
}

/// usvg: a percent side is `view_box_side * (number / 100)` in `f32`, a missing side is
/// 100%. Without a valid viewBox usvg falls back to a 100x100 default; the probe is
/// stricter and refuses (`svg has no size`).
fn svg_resolve(d: SvgDim, view_box_side: Option<f32>) -> Result<f32, ForgeError> {
    match (d, view_box_side) {
        (SvgDim::Px(v), _) => Ok(v),
        (SvgDim::Percent(p), Some(side)) => Ok(side * p),
        // usvg computes `side * (100.0 / 100.0)`, which is exactly `side`.
        (SvgDim::Missing, Some(side)) => Ok(side),
        _ => Err(corrupt("svg has no size")),
    }
}

/// usvg's `Size::from_wh` requires a finite value > 0. Rasterisers then round
/// (`Size::to_int_size`: `max(1, round)`); the probe takes the ceiling, which is never
/// smaller.
fn svg_to_u32(v: f32) -> Result<u32, ForgeError> {
    if v.is_nan() || v <= 0.0 {
        return Err(corrupt("svg has no size"));
    }
    let c = f64::from(v).ceil();
    if c.is_finite() && c <= f64::from(u32::MAX) {
        Ok(c as u32)
    } else {
        Err(corrupt("svg size out of range"))
    }
}

/// SVG size from the ROOT start tag only. The document body is never parsed or walked, so
/// `<use>` expansion, deep nesting and entity tricks cannot cost anything here. The prolog
/// (BOM, declaration, PIs, comments, DOCTYPE without internal subset) is skipped lexically;
/// an external DOCTYPE id is skipped, never fetched.
fn svg_dims(bytes: &[u8]) -> Result<(u32, u32), ForgeError> {
    let b = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let mut i = 0usize;
    let root = loop {
        i += b
            .get(i..)
            .unwrap_or_default()
            .iter()
            .take_while(|c| c.is_ascii_whitespace())
            .count();
        let rest = b.get(i..).unwrap_or_default();
        let next = if rest.starts_with(b"<?") {
            skip_to(b, i + 2, b"?>")
        } else if rest.starts_with(b"<!--") {
            skip_to(b, i + 4, b"-->")
        } else if rest.starts_with(b"<!DOCTYPE") {
            Some(skip_doctype(b, i + 9)?)
        } else if rest.first() == Some(&b'<') && !matches!(rest.get(1), Some(b'!' | b'?' | b'/')) {
            break i;
        } else {
            None
        };
        i = next.ok_or_else(|| corrupt("svg parse failed"))?;
    };
    let window = b.get(root..).unwrap_or_default();
    let window = window.get(..SVG_MAX_ROOT_TAG + 1).unwrap_or(window);
    let (end, selfclose) = match skip_tag(window, 1) {
        Some((end, sc)) if end <= SVG_MAX_ROOT_TAG => (end, sc),
        Some(_) => return Err(corrupt("svg root tag too large")),
        None if window.len() > SVG_MAX_ROOT_TAG => return Err(corrupt("svg root tag too large")),
        None => return Err(corrupt("svg parse failed")),
    };
    let tag = window
        .get(..end)
        .ok_or_else(|| corrupt("svg parse failed"))?;
    let tag = std::str::from_utf8(tag).map_err(|_| corrupt("svg is not utf-8"))?;
    let name = tag
        .get(1..)
        .and_then(|t| {
            t.split(|c: char| c.is_ascii_whitespace() || c == '/' || c == '>')
                .next()
        })
        .unwrap_or_default();
    if name != "svg" && !name.ends_with(":svg") {
        return Err(corrupt("svg parse failed"));
    }
    // Parse only this slice, closed as an empty document, with DTDs refused.
    let xml = if selfclose {
        tag.to_owned()
    } else {
        format!("{tag}</{name}>")
    };
    let doc = roxmltree::Document::parse_with_options(
        &xml,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 16,
            // No resolver: an external entity is never fetched (it would error if referenced).
            entity_resolver: None,
        },
    )
    .map_err(|_| corrupt("svg parse failed"))?;
    let el = doc.root_element();
    let vb = svg_view_box(crate::svg::usvg_attr(el, "viewBox"));
    let w = svg_resolve(
        svg_dim(crate::svg::usvg_attr(el, "width"))?,
        vb.map(|v| v.0),
    )?;
    let h = svg_resolve(
        svg_dim(crate::svg::usvg_attr(el, "height"))?,
        vb.map(|v| v.1),
    )?;
    Ok((svg_to_u32(w)?, svg_to_u32(h)?))
}

pub(crate) fn le16(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        b.get(o..o.checked_add(2)?)?.try_into().ok()?,
    ))
}

/// Effective size of a BMP-style ICO entry: the larger of the directory size (0 means 256)
/// and the entry's own BITMAPINFOHEADER size, because decoders trust the inner header.
fn ico_bmp_entry_dims(entry: &[u8], data: &[u8]) -> Result<(u32, u32), ForgeError> {
    let bad = || corrupt("ico entry invalid");
    let dir = |v: Option<&u8>| match v {
        Some(0) => 256,
        Some(&n) => u32::from(n),
        None => 0,
    };
    let (hw, hh) = match le32(data, 0).ok_or_else(bad)? {
        12 => (
            u32::from(le16(data, 4).ok_or_else(bad)?),
            u32::from(le16(data, 6).ok_or_else(bad)?), // core header: not doubled
        ),
        n if n >= 40 => {
            let w = le32(data, 4).ok_or_else(bad)? as i32;
            let h = le32(data, 8).ok_or_else(bad)? as i32;
            (w.unsigned_abs(), h.unsigned_abs() / 2) // ICO stores XOR + AND mask height
        }
        _ => return Err(bad()),
    };
    if hw == 0 || hh == 0 || hw > ICO_MAX_SIDE || hh > ICO_MAX_SIDE {
        return Err(bad());
    }
    Ok((dir(entry.first()).max(hw), dir(entry.get(1)).max(hh)))
}

/// The ICO entry a converter decodes: the largest by effective area (the same entry the
/// probe's pixel limit is based on).
pub(crate) struct IcoPick<'a> {
    pub dims: (u32, u32),
    /// Entry bytes from its offset, cut at its directory length (or the file end).
    pub data: &'a [u8],
    pub is_png: bool,
}

/// Parse the ICO directory by hand (largest entry by effective area, so the pixel limit
/// also covers any entry hidden behind a small one). PNG entries are read from their IHDR
/// and BMP entries from their own header; the `image` ICO decoder is never used because
/// it builds the inner PNG decoder with no allocation limits.
pub(crate) fn ico_select(b: &[u8]) -> Result<IcoPick<'_>, ForgeError> {
    let count = usize::from(le16(b, 4).ok_or_else(|| corrupt("ico directory truncated"))?);
    if count == 0 {
        return Err(corrupt("ico has no images"));
    }
    if count > ICO_MAX_ENTRIES {
        return Err(corrupt("ico has too many entries"));
    }
    let area = |d: (u32, u32)| u64::from(d.0) * u64::from(d.1);
    let mut best: Option<IcoPick<'_>> = None;
    for i in 0..count {
        let entry = i
            .checked_mul(16)
            .and_then(|o| o.checked_add(6))
            .and_then(|o| b.get(o..o.checked_add(16)?))
            .ok_or_else(|| corrupt("ico directory truncated"))?;
        let offset = le32(entry, 12).and_then(|o| usize::try_from(o).ok());
        let data = offset
            .and_then(|o| b.get(o..))
            .ok_or_else(|| corrupt("ico entry out of range"))?;
        let len = le32(entry, 8).and_then(|n| usize::try_from(n).ok());
        let data = len.and_then(|n| data.get(..n)).unwrap_or(data);
        let is_png = data.starts_with(b"\x89PNG\r\n\x1a\n");
        let dims = if is_png {
            png_ihdr_dims(data).ok_or_else(|| corrupt("ico png invalid"))?
        } else {
            ico_bmp_entry_dims(entry, data)?
        };
        if best.as_ref().is_none_or(|p| area(dims) > area(p.dims)) {
            best = Some(IcoPick { dims, data, is_png });
        }
    }
    best.ok_or_else(|| corrupt("ico has no images"))
}

fn ico_dims(b: &[u8]) -> Result<(u32, u32), ForgeError> {
    ico_select(b).map(|p| p.dims)
}

// ---- AVIF (ISOBMFF `ispe`) ----

struct BoxScan {
    budget: u32,
    best: Option<(u32, u32)>,
}

fn scan_boxes(data: &[u8], depth: u8, st: &mut BoxScan) {
    let mut pos = 0usize;
    while pos < data.len() {
        if st.budget == 0 {
            return;
        }
        st.budget -= 1;
        let (Some(size), Some(kind)) = (
            be32(data, pos),
            pos.checked_add(4)
                .and_then(|s| Some(s..s.checked_add(4)?))
                .and_then(|r| data.get(r)),
        ) else {
            return;
        };
        let (header, end) = match size {
            0 => (8usize, Some(data.len())),
            1 => {
                let big = pos
                    .checked_add(8)
                    .and_then(|o| data.get(o..o.checked_add(8)?))
                    .and_then(|s| <[u8; 8]>::try_from(s).ok())
                    .map(u64::from_be_bytes)
                    .and_then(|n| usize::try_from(n).ok());
                (16, big.and_then(|n| pos.checked_add(n)))
            }
            n => (8, pos.checked_add(n as usize)),
        };
        let Some(end) = end else { return };
        let Some(payload) = pos
            .checked_add(header)
            .filter(|&s| s <= end)
            .and_then(|s| data.get(s..end))
        else {
            return; // box shorter than its header or past the buffer
        };
        match kind {
            b"meta" if depth < BMFF_MAX_DEPTH => {
                // `meta` is a full box: skip 4 bytes of version/flags.
                if let Some(inner) = payload.get(4..) {
                    scan_boxes(inner, depth + 1, st);
                }
            }
            b"iprp" | b"ipco" if depth < BMFF_MAX_DEPTH => scan_boxes(payload, depth + 1, st),
            b"ispe" => {
                if let (Some(w), Some(h)) = (be32(payload, 4), be32(payload, 8)) {
                    let area = |d: (u32, u32)| u64::from(d.0) * u64::from(d.1);
                    // Largest extent wins so the pixel limit is never under-reported.
                    if st.best.is_none_or(|b| area((w, h)) > area(b)) {
                        st.best = Some((w, h));
                    }
                }
            }
            _ => {}
        }
        pos = end;
    }
}

fn avif_dims(bytes: &[u8]) -> Result<(u32, u32), ForgeError> {
    let mut st = BoxScan {
        budget: BMFF_MAX_BOXES,
        best: None,
    };
    scan_boxes(bytes, 0, &mut st);
    st.best.ok_or_else(|| corrupt("avif has no ispe box"))
}

// ---- animation scan (container walk, no decode) ----

fn is_animated(bytes: &[u8], format: Format) -> bool {
    match format {
        Format::Gif => gif_animated(bytes),
        Format::Png => png_animated(bytes),
        Format::WebP => webp_animated(bytes),
        _ => None,
    }
    .unwrap_or(false)
}

/// Skip GIF data sub-blocks starting at `pos`; returns the offset after the terminator.
fn skip_sub_blocks(b: &[u8], mut pos: usize) -> Option<usize> {
    loop {
        let n = usize::from(*b.get(pos)?);
        pos = pos.checked_add(1)?.checked_add(n)?;
        if n == 0 {
            return Some(pos);
        }
    }
}

fn gif_color_table(flags: u8) -> usize {
    if flags & 0x80 != 0 {
        3usize << ((flags & 7) + 1)
    } else {
        0
    }
}

/// Size of the first image descriptor. It can be larger than the logical screen that
/// `probe` and `GifDecoder::dimensions()` report, and the decoder allocates a buffer of
/// this size, so the converter checks it too. `None` when no descriptor is found.
pub(crate) fn gif_first_frame_dims(b: &[u8]) -> Option<(u32, u32)> {
    let mut pos = 13usize.checked_add(gif_color_table(*b.get(10)?))?;
    loop {
        match *b.get(pos)? {
            0x21 => pos = skip_sub_blocks(b, pos.checked_add(2)?)?,
            0x2C => {
                let w = le16(b, pos.checked_add(5)?)?;
                let h = le16(b, pos.checked_add(7)?)?;
                return Some((u32::from(w), u32::from(h)));
            }
            _ => return None,
        }
    }
}

fn gif_animated(b: &[u8]) -> Option<bool> {
    let mut pos = 13usize.checked_add(gif_color_table(*b.get(10)?))?;
    let mut images = 0u32;
    loop {
        match *b.get(pos)? {
            0x21 => pos = skip_sub_blocks(b, pos.checked_add(2)?)?, // extension: label + sub-blocks
            0x2C => {
                images += 1;
                if images > 1 {
                    return Some(true);
                }
                let flags = *b.get(pos.checked_add(9)?)?;
                // descriptor (10) + local table + LZW min code size (1)
                pos = pos
                    .checked_add(10)?
                    .checked_add(gif_color_table(flags))?
                    .checked_add(1)?;
                pos = skip_sub_blocks(b, pos)?;
            }
            _ => return Some(false), // trailer (0x3B) or garbage
        }
    }
}

fn png_animated(b: &[u8]) -> Option<bool> {
    let mut pos = 8usize;
    loop {
        let len = be32(b, pos)? as usize;
        let kind = b.get(pos.checked_add(4)?..pos.checked_add(8)?)?;
        match kind {
            b"acTL" => return Some(true),
            b"IDAT" | b"IEND" => return Some(false),
            _ => {}
        }
        pos = pos.checked_add(12)?.checked_add(len)?; // len + type + data + crc
    }
}

fn webp_animated(b: &[u8]) -> Option<bool> {
    let mut pos = 12usize;
    loop {
        let kind = b.get(pos..pos.checked_add(4)?)?;
        let size = le32(b, pos.checked_add(4)?)? as usize;
        match kind {
            b"ANIM" | b"ANMF" => return Some(true),
            b"VP8X" => {
                if b.get(pos.checked_add(8)?)? & 0x02 != 0 {
                    return Some(true);
                }
            }
            b"VP8 " | b"VP8L" => return Some(false),
            _ => {}
        }
        // chunk payloads are padded to an even length
        pos = pos
            .checked_add(8)?
            .checked_add(size)?
            .checked_add(size & 1)?;
    }
}
