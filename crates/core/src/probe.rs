//! Format sniffing and header-only probing with size/pixel limits.
//!
//! Everything here works on untrusted bytes without decoding pixels. Every index is
//! bounds-checked (`get`, checked/saturating arithmetic) so malformed input yields an
//! error, never a panic, and no allocation is proportional to a size the input claims.

use std::fmt::Display;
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
const MAX_MESSAGE_CHARS: usize = 120;
const BMFF_MAX_DEPTH: u8 = 6;
const BMFF_MAX_BOXES: u32 = 4096;
const AVIF_MAX_COMPAT_BRANDS: usize = 32;

fn be32(b: &[u8], o: usize) -> Option<u32> {
    let end = o.checked_add(4)?;
    Some(u32::from_be_bytes(b.get(o..end)?.try_into().ok()?))
}

fn le32(b: &[u8], o: usize) -> Option<u32> {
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

/// Truncate decoder text so it is short and printable (never echoes raw input).
fn short(msg: impl Display) -> String {
    msg.to_string()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_MESSAGE_CHARS)
        .collect()
}

fn corrupt(msg: impl Display) -> ForgeError {
    ForgeError::Corrupt(short(msg))
}

/// Validate size limits and read dimensions from the header without decoding pixels.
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

fn png_ihdr_dims(b: &[u8]) -> Option<(u32, u32)> {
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
        Format::Ico => image::ImageFormat::Ico,
        Format::Tiff => image::ImageFormat::Tiff,
        Format::Tga => image::ImageFormat::Tga,
        Format::Qoi => image::ImageFormat::Qoi,
        Format::Pnm => image::ImageFormat::Pnm,
        Format::Avif | Format::Svg => {
            return Err(ForgeError::Unsupported {
                format,
                write: false,
            });
        }
    };
    image::ImageReader::with_format(Cursor::new(bytes), fmt)
        .into_dimensions()
        .map_err(corrupt)
}

fn svg_dims(bytes: &[u8]) -> Result<(u32, u32), ForgeError> {
    // No external resource of any kind is ever loaded: both href resolvers refuse.
    let opt = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_data(bytes, &opt).map_err(corrupt)?;
    let size = tree.size();
    let (w, h) = (size.width(), size.height());
    if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
        return Err(corrupt("svg has no usable size"));
    }
    // `as` saturates for f32 -> u32.
    Ok((w.ceil() as u32, h.ceil() as u32))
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
