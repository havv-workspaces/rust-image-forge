//! probe -> decode (first frame) -> orientation -> ICC -> sRGB -> resize -> encode.
//!
//! Allocation rules (untrusted input):
//! - `probe` is only a pre-filter. Every decoder gets explicit `image::Limits`, and the size
//!   the decoder itself reports is re-checked against `Limits::max_pixels` (and its byte
//!   size against the allocation budget) before the pixel buffer is allocated.
//! - ICO is never decoded through `image`'s ICO decoder (it builds the inner PNG decoder
//!   without limits and allocates before its size checks). The entry is chosen from the
//!   hand-parsed directory and decoded here: PNG entries via `PngDecoder::with_limits`,
//!   BMP entries by a small bounds-checked decoder in this file.
//! - PNG gets a small internal byte budget for metadata chunks, so a compressed `iCCP` bomb
//!   is dropped by the decoder instead of being inflated.
//! - All error text is a fixed literal; decoder/encoder messages are never forwarded.

use std::io::Cursor;

use crate::wide::Rgba16Image;
#[cfg(feature = "avif-encode")]
use image::codecs::avif::AvifEncoder;
use image::codecs::{
    bmp::BmpEncoder, gif::GifEncoder, ico::IcoEncoder, jpeg::JpegEncoder, png::PngDecoder,
    png::PngEncoder, pnm::PnmEncoder, qoi::QoiEncoder, tga::TgaEncoder, tiff::TiffEncoder,
    webp::WebPEncoder,
};
use image::metadata::Orientation;
use image::{DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder, ImageError, RgbaImage};

use crate::probe::{corrupt, le16, le32, png_ihdr_dims};
use crate::{ForgeError, Format, Limits, Options, color, probe, resize, svg};

/// PNG decoder budget for everything except the pixel buffer (metadata chunks, `iCCP`
/// inflation, row buffers): 8 MiB plus two output rows.
const PNG_META_BUDGET: u64 = 8 << 20;
/// ICO targets are at most 256x256 (format limit).
const ICO_MAX_SIDE: u32 = 256;
#[cfg(feature = "avif-encode")]
const AVIF_SPEED: u8 = 6;
const GIF_SPEED: i32 = 10;
/// AVIF output is refused above this many pixels (and above `Limits::max_pixels`).
pub const AVIF_MAX_ENCODE_PIXELS: u64 = 16_000_000;
/// Slack on top of the GIF screen buffer for the decoder's own small allocations.
const GIF_ALLOC_MARGIN: u64 = 64 << 10;

/// Allocation budget for one decoded image: two RGBA8 buffers of `max_pixels`
/// (or one RGBA16).
fn max_alloc(limits: &Limits) -> u64 {
    limits.max_pixels.saturating_mul(4 * 2)
}

/// `image::Limits` for every decoder built here.
fn decoder_limits(limits: &Limits) -> image::Limits {
    let side = u32::try_from(limits.max_pixels).unwrap_or(u32::MAX);
    let mut l = image::Limits::default();
    l.max_image_width = Some(side);
    l.max_image_height = Some(side);
    l.max_alloc = Some(max_alloc(limits));
    l
}

pub(crate) fn check_pixels(w: u32, h: u32, limits: &Limits) -> Result<(), ForgeError> {
    if w == 0 || h == 0 {
        return Err(corrupt("image has a zero dimension"));
    }
    let pixels = u64::from(w) * u64::from(h);
    if pixels > limits.max_pixels {
        return Err(ForgeError::TooManyPixels { pixels });
    }
    Ok(())
}

fn decode_error(e: ImageError, format: Format) -> ForgeError {
    match e {
        ImageError::Limits(_) => corrupt("decoder limits exceeded"),
        ImageError::Unsupported(_) => ForgeError::Unsupported {
            format,
            write: false,
        },
        ImageError::IoError(_) => corrupt(match format {
            Format::Jpeg => "jpeg data truncated",
            Format::Png => "png data truncated",
            _ => "image data truncated",
        }),
        _ => corrupt(match format {
            Format::Jpeg => "jpeg data invalid",
            Format::Png => "png data invalid",
            Format::Gif => "gif data invalid",
            Format::WebP => "webp data invalid",
            Format::Bmp => "bmp data invalid",
            Format::Ico => "ico data invalid",
            Format::Tiff => "tiff data invalid",
            Format::Tga => "tga data invalid",
            Format::Qoi => "qoi data invalid",
            Format::Pnm => "pnm data invalid",
            Format::Avif | Format::Svg => "image data invalid",
        }),
    }
}

fn image_format(f: Format) -> Option<image::ImageFormat> {
    Some(match f {
        Format::Jpeg => image::ImageFormat::Jpeg,
        Format::Png => image::ImageFormat::Png,
        Format::Gif => image::ImageFormat::Gif,
        Format::WebP => image::ImageFormat::WebP,
        Format::Bmp => image::ImageFormat::Bmp,
        Format::Tiff => image::ImageFormat::Tiff,
        Format::Tga => image::ImageFormat::Tga,
        Format::Qoi => image::ImageFormat::Qoi,
        Format::Pnm => image::ImageFormat::Pnm,
        Format::Ico | Format::Avif | Format::Svg => return None,
    })
}

struct Decoded {
    rgba: RgbaImage,
    orientation: Orientation,
    icc: Option<Vec<u8>>,
}

/// Re-check the decoder's own size, read orientation and ICC, then decode the first
/// frame (GIF / APNG / animated WebP decoders yield the first frame through
/// `ImageDecoder`; no other frame is decoded) and convert to RGBA8 once.
fn finish<D: ImageDecoder>(
    mut d: D,
    format: Format,
    limits: &Limits,
) -> Result<Decoded, ForgeError> {
    let (w, h) = d.dimensions();
    check_pixels(w, h, limits)?;
    if d.total_bytes() > max_alloc(limits) {
        return Err(ForgeError::TooManyPixels {
            pixels: u64::from(w) * u64::from(h),
        });
    }
    let orientation = d.orientation().unwrap_or(Orientation::NoTransforms);
    let icc = d
        .icc_profile()
        .ok()
        .flatten()
        .filter(|p| p.len() <= color::MAX_ICC_BYTES);
    let img = DynamicImage::from_decoder(d).map_err(|e| decode_error(e, format))?;
    Ok(Decoded {
        rgba: img.into_rgba8(),
        orientation,
        icc,
    })
}

fn decode_generic(bytes: &[u8], format: Format, limits: &Limits) -> Result<Decoded, ForgeError> {
    let fmt = image_format(format).ok_or(ForgeError::Unsupported {
        format,
        write: false,
    })?;
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), fmt);
    reader.limits(decoder_limits(limits));
    let d = reader.into_decoder().map_err(|e| decode_error(e, format))?;
    finish(d, format, limits)
}

fn png_decoder<'a>(
    bytes: &'a [u8],
    format: Format,
    limits: &Limits,
) -> Result<PngDecoder<Cursor<&'a [u8]>>, ForgeError> {
    let (w, _) = png_ihdr_dims(bytes).ok_or_else(|| corrupt("png data invalid"))?;
    let row = u64::from(w).saturating_mul(8);
    let mut inner = decoder_limits(limits);
    inner.max_alloc = Some(PNG_META_BUDGET.saturating_add(row.saturating_mul(2)));
    let mut d =
        PngDecoder::with_limits(Cursor::new(bytes), inner).map_err(|e| decode_error(e, format))?;
    // Image-level limits for the pixel buffer; the png crate keeps the small budget.
    d.set_limits(decoder_limits(limits))
        .map_err(|e| decode_error(e, format))?;
    Ok(d)
}

fn decode_png(bytes: &[u8], format: Format, limits: &Limits) -> Result<Decoded, ForgeError> {
    finish(png_decoder(bytes, format, limits)?, format, limits)
}

fn is_wide(c: image::ColorType) -> bool {
    use image::ColorType::{L16, La16, Rgb16, Rgba16};
    matches!(c, L16 | La16 | Rgb16 | Rgba16)
}

/// Decode a 16-bit PNG/TIFF without an ICC profile to RGBA16, oriented. `None` means "use the 8-bit path":
/// not a 16-bit source, an ICC profile to honour, or buffers beyond the 16-bit budget.
fn decode_wide<D: ImageDecoder>(
    mut d: D,
    format: Format,
    limits: &Limits,
) -> Result<Option<Rgba16Image>, ForgeError> {
    if !is_wide(d.color_type()) {
        return Ok(None);
    }
    let (w, h) = d.dimensions();
    check_pixels(w, h, limits)?;
    if crate::wide::planned_bytes(w, h) > crate::wide::MAX_WIDE_BYTES {
        return Ok(None);
    }
    if d.icc_profile().ok().flatten().is_some() {
        return Ok(None);
    }
    let orientation = d.orientation().unwrap_or(Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(d).map_err(|e| decode_error(e, format))?;
    if orientation != Orientation::NoTransforms {
        img.apply_orientation(orientation);
    }
    Ok(Some(img.into_rgba16()))
}

/// The 16-bit pipeline for a PNG/TIFF source: decode, edit, resize, all at 16 bits.
fn prepare_wide(
    bytes: &[u8],
    opts: &Options,
    limits: &Limits,
    format: Format,
) -> Result<Option<Rgba16Image>, ForgeError> {
    let img = match format {
        Format::Png => decode_wide(png_decoder(bytes, format, limits)?, format, limits)?,
        Format::Tiff => {
            let mut reader =
                image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Tiff);
            reader.limits(decoder_limits(limits));
            let d = reader.into_decoder().map_err(|e| decode_error(e, format))?;
            decode_wide(d, format, limits)?
        }
        _ => None,
    };
    let Some(img) = img else { return Ok(None) };
    let img = match &opts.recipe {
        Some(r) => crate::edit::apply_rgba16(img, r),
        None => img,
    };
    let (mw, mh) = target_box(opts);
    let (w, h) = img.dimensions();
    let (nw, nh) = fit(w, h, mw, mh);
    if (nw, nh) == (w, h) {
        return Ok(Some(img));
    }
    resize::lanczos3_rgba16(&img, nw, nh).map(Some)
}

/// GIF: `dimensions()` (and the probe) report the logical screen, but `image` decodes a
/// first frame that does not fit the screen into a separate frame-sized buffer, reserved
/// only against `max_alloc`. So the first frame's own size is checked against the pixel
/// limit, and the decoder's allocation budget is capped at the screen buffer: a frame
/// larger than the screen fails before its buffer is allocated.
fn decode_gif(bytes: &[u8], limits: &Limits) -> Result<Decoded, ForgeError> {
    let (fw, fh) = probe::gif_first_frame_dims(bytes).ok_or_else(|| corrupt("gif data invalid"))?;
    check_pixels(fw, fh, limits)?;
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Gif);
    reader.limits(decoder_limits(limits));
    let mut d = reader
        .into_decoder()
        .map_err(|e| decode_error(e, Format::Gif))?;
    let (w, h) = d.dimensions();
    check_pixels(w, h, limits)?;
    let mut l = decoder_limits(limits);
    l.max_alloc = Some((u64::from(w) * u64::from(h) * 4).saturating_add(GIF_ALLOC_MARGIN));
    d.set_limits(l).map_err(|e| decode_error(e, Format::Gif))?;
    finish(d, Format::Gif, limits)
}

fn decode_ico(bytes: &[u8], limits: &Limits) -> Result<Decoded, ForgeError> {
    let pick = probe::ico_select(bytes)?;
    if pick.is_png {
        return decode_png(pick.data, Format::Ico, limits);
    }
    Ok(Decoded {
        rgba: decode_ico_bmp(pick.data, limits)?,
        orientation: Orientation::NoTransforms,
        icc: None,
    })
}

/// BMP data inside an ICO: BITMAPINFOHEADER (no file header), height doubled for the AND
/// mask, uncompressed 1/4/8/24/32 bpp. Everything is bounds-checked, and the output buffer
/// is allocated only after the header passed the pixel limit and the pixel data is known
/// to be present in full. Other variants are refused with a fixed message.
fn decode_ico_bmp(d: &[u8], limits: &Limits) -> Result<RgbaImage, ForgeError> {
    let bad = || corrupt("ico entry invalid");
    let header = le32(d, 0).ok_or_else(bad)?;
    if header < 40 {
        return Err(corrupt("ico bmp variant not supported"));
    }
    let raw_w = le32(d, 4).ok_or_else(bad)? as i32;
    let raw_h = le32(d, 8).ok_or_else(bad)? as i32;
    let bpp = le16(d, 14).ok_or_else(bad)?;
    let compression = le32(d, 16).ok_or_else(bad)?;
    let colors_used = le32(d, 32).ok_or_else(bad)?;
    if compression != 0 || !matches!(bpp, 1 | 4 | 8 | 24 | 32) {
        return Err(corrupt("ico bmp variant not supported"));
    }
    let w = raw_w.unsigned_abs();
    let h = raw_h.unsigned_abs() / 2;
    let top_down = raw_h < 0;
    check_pixels(w, h, limits)?;

    let palette_len: u64 = if bpp <= 8 {
        let max = 1u64 << bpp;
        let n = if colors_used == 0 {
            max
        } else {
            u64::from(colors_used)
        };
        if n > max {
            return Err(bad());
        }
        n
    } else {
        0
    };
    let palette_start = u64::from(header);
    let pixel_start = palette_start.saturating_add(palette_len * 4);
    let stride = (u64::from(w) * u64::from(bpp)).div_ceil(32) * 4;
    let mask_stride = u64::from(w).div_ceil(32) * 4;
    let xor_end = pixel_start.saturating_add(stride.saturating_mul(u64::from(h)));
    let len = d.len() as u64;
    if xor_end > len {
        return Err(corrupt("ico entry truncated"));
    }
    let has_mask = xor_end.saturating_add(mask_stride.saturating_mul(u64::from(h))) <= len;
    let to_usize = |v: u64| usize::try_from(v).map_err(|_| bad());
    let (palette_start, pixel_start, stride, mask_stride, xor_end) = (
        to_usize(palette_start)?,
        to_usize(pixel_start)?,
        to_usize(stride)?,
        to_usize(mask_stride)?,
        to_usize(xor_end)?,
    );
    let palette = d.get(palette_start..pixel_start).ok_or_else(bad)?;

    let out_len = usize::try_from(u64::from(w) * u64::from(h) * 4).map_err(|_| {
        ForgeError::TooManyPixels {
            pixels: u64::from(w) * u64::from(h),
        }
    })?;
    let mut out = vec![0u8; out_len];
    let row_out = to_usize(u64::from(w) * 4)?;
    for (y, dst) in out.chunks_exact_mut(row_out.max(1)).enumerate() {
        let stored = if top_down {
            y
        } else {
            (h as usize).saturating_sub(1).saturating_sub(y)
        };
        let src = stored
            .checked_mul(stride)
            .and_then(|o| o.checked_add(pixel_start))
            .and_then(|o| d.get(o..o.checked_add(stride)?))
            .ok_or_else(bad)?;
        for (x, px) in dst.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let rgba = match bpp {
                24 => src
                    .as_chunks::<3>()
                    .0
                    .get(x)
                    .map(|&[b, g, r]| [r, g, b, 255]),
                32 => src
                    .as_chunks::<4>()
                    .0
                    .get(x)
                    .map(|&[b, g, r, a]| [r, g, b, a]),
                _ => {
                    // 1/4/8 bpp: MSB-first indices into the BGRx palette; an index past
                    // the palette is black, as in common decoders.
                    let bits = usize::from(bpp);
                    let bit = x.checked_mul(bits).ok_or_else(bad)?;
                    let byte = src.get(bit / 8).copied().ok_or_else(bad)?;
                    let shift = 8usize.saturating_sub(bits).saturating_sub(bit % 8);
                    let mask = (1u16 << bits) - 1;
                    let idx = usize::from((u16::from(byte) >> shift) & mask);
                    let c = palette.as_chunks::<4>().0.get(idx);
                    Some(c.map_or([0, 0, 0, 255], |&[b, g, r, _]| [r, g, b, 255]))
                }
            }
            .ok_or_else(bad)?;
            *px = rgba;
        }
        if has_mask {
            let m = stored
                .checked_mul(mask_stride)
                .and_then(|o| o.checked_add(xor_end))
                .and_then(|o| d.get(o..o.checked_add(mask_stride)?))
                .ok_or_else(bad)?;
            for (x, px) in dst.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let set = m.get(x / 8).is_some_and(|b| b & (0x80 >> (x % 8)) != 0);
                if set {
                    px[3] = 0;
                }
            }
        }
    }
    RgbaImage::from_raw(w, h, out).ok_or_else(bad)
}

/// The recipe's edits (crop, rotate, flip, tone), applied before the resize box so the box judges the edited size.
fn edit_first(img: RgbaImage, opts: &Options) -> RgbaImage {
    match &opts.recipe {
        Some(r) => crate::edit::apply_rgba8(img, r),
        None => img,
    }
}

/// Fit inside the box keeping the aspect ratio; never upscale. Integer maths in u64.
fn fit(w: u32, h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let (mw, mh) = (max_w.max(1), max_h.max(1));
    if w <= mw && h <= mh {
        return (w, h);
    }
    let (w64, h64, mw64, mh64) = (
        u64::from(w).max(1),
        u64::from(h).max(1),
        u64::from(mw),
        u64::from(mh),
    );
    if w64 * mh64 >= h64 * mw64 {
        let nh = (h64 * mw64 + w64 / 2) / w64;
        (mw, u32::try_from(nh.clamp(1, mh64)).unwrap_or(mh))
    } else {
        let nw = (w64 * mh64 + h64 / 2) / h64;
        (u32::try_from(nw.clamp(1, mw64)).unwrap_or(mw), mh)
    }
}

/// The box the output must fit in (ICO targets are capped at 256x256).
fn target_box(opts: &Options) -> (u32, u32) {
    let (mut mw, mut mh) = (
        opts.max_width.unwrap_or(u32::MAX),
        opts.max_height.unwrap_or(u32::MAX),
    );
    if opts.target == Format::Ico {
        mw = mw.min(ICO_MAX_SIDE);
        mh = mh.min(ICO_MAX_SIDE);
    }
    (mw, mh)
}

/// Fit into the target box with a streaming Lanczos3 (no full-size float temporary).
fn resize(img: RgbaImage, opts: &Options) -> Result<RgbaImage, ForgeError> {
    let (mw, mh) = target_box(opts);
    let (w, h) = img.dimensions();
    let (nw, nh) = fit(w, h, mw, mh);
    if (nw, nh) == (w, h) {
        Ok(img)
    } else {
        resize::lanczos3_rgba(&img, nw, nh)
    }
}

/// AVIF encoding (rav1e) is slow: seconds per megapixel natively, more in wasm.
fn check_avif_size(w: u32, h: u32, cap: u64) -> Result<(), ForgeError> {
    if u64::from(w) * u64::from(h) > cap {
        return Err(ForgeError::Encode("image too large for avif"));
    }
    Ok(())
}

/// Decode, orient, colour-manage and resize untrusted bytes into RGBA8 sRGB pixels.
///
/// SVG input is limited to 2 MiB of source (`Corrupt("svg too large")`) and is refused
/// when it is statically too expensive to parse or render (style sheets, gradients,
/// filters, painted area, dashes, references). These bounds are estimates: callers
/// running in a browser should still interrupt very long conversions with a watchdog.
pub fn prepare(bytes: &[u8], opts: &Options, limits: &Limits) -> Result<RgbaImage, ForgeError> {
    let p = probe(bytes, limits)?;
    if let Some(wide) = prepare_wide(bytes, opts, limits, p.format)? {
        return Ok(crate::wide::dither_to_rgba8(&wide));
    }
    let decoded = match p.format {
        Format::Avif => {
            return Err(ForgeError::Unsupported {
                format: Format::Avif,
                write: false,
            });
        }
        Format::Svg => return resize(edit_first(svg::rasterize(bytes, opts, limits)?, opts), opts),
        Format::Ico => decode_ico(bytes, limits)?,
        Format::Png => decode_png(bytes, Format::Png, limits)?,
        Format::Gif => decode_gif(bytes, limits)?,
        f => decode_generic(bytes, f, limits)?,
    };
    let mut rgba = decoded.rgba;
    if decoded.orientation != Orientation::NoTransforms {
        let mut dynimg = DynamicImage::ImageRgba8(rgba);
        dynimg.apply_orientation(decoded.orientation);
        rgba = dynimg.into_rgba8(); // still Rgba8: no conversion
    }
    let rgba = color::to_srgb(rgba, decoded.icc);
    resize(edit_first(rgba, opts), opts)
}

/// Pixels the browser decoded (AVIF): check the limit and the buffer size, then resize.
pub fn prepare_rgba(
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    opts: &Options,
    limits: &Limits,
) -> Result<RgbaImage, ForgeError> {
    check_pixels(width, height, limits)?;
    let img = RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| corrupt("rgba buffer size mismatch"))?;
    if img.as_raw().len() as u64 != u64::from(width) * u64::from(height) * 4 {
        return Err(corrupt("rgba buffer size mismatch"));
    }
    resize(edit_first(img, opts), opts)
}

/// Straight-alpha RGBA -> RGB composited onto `bg`.
fn flatten(img: &RgbaImage, bg: [u8; 3]) -> Vec<u8> {
    let mut out = Vec::with_capacity(img.as_raw().len() / 4 * 3);
    for p in img.pixels() {
        let [r, g, b, a] = p.0;
        let a = u16::from(a);
        for (c, k) in [r, g, b].into_iter().zip(bg) {
            let v = (u16::from(c) * a + u16::from(k) * (255 - a) + 127) / 255;
            out.push(u8::try_from(v).unwrap_or(255));
        }
    }
    out
}

fn encode_error(e: ImageError) -> ForgeError {
    ForgeError::Encode(match e {
        ImageError::Parameter(_) | ImageError::Limits(_) | ImageError::Unsupported(_) => {
            "image size or type not supported by target format"
        }
        _ => "encoder failed",
    })
}

/// TGA has no magic bytes; the v2 footer makes the output recognisable (`sniff`).
const TGA_FOOTER: &[u8; 26] = b"\0\0\0\0\0\0\0\0TRUEVISION-XFILE.\0";

/// Encode RGBA8 sRGB pixels. Encoders are given no metadata (no EXIF/XMP/ICC is written).
pub fn encode(img: &RgbaImage, opts: &Options) -> Result<Vec<u8>, ForgeError> {
    let (w, h) = img.dimensions();
    let q = opts.quality.clamp(1, 100);
    let rgba = img.as_raw().as_slice();
    let mut out = Vec::new();
    let r = match opts.target {
        Format::Jpeg => JpegEncoder::new_with_quality(&mut out, q).write_image(
            &flatten(img, opts.background),
            w,
            h,
            ExtendedColorType::Rgb8,
        ),
        Format::Pnm => PnmEncoder::new(&mut out)
            .with_subtype(image::codecs::pnm::PnmSubtype::Pixmap(
                image::codecs::pnm::SampleEncoding::Binary,
            ))
            .write_image(
                &flatten(img, opts.background),
                w,
                h,
                ExtendedColorType::Rgb8,
            ),
        Format::Png => PngEncoder::new(&mut out).write_image(rgba, w, h, ExtendedColorType::Rgba8),
        Format::WebP => {
            WebPEncoder::new_lossless(&mut out).write_image(rgba, w, h, ExtendedColorType::Rgba8)
        }
        #[cfg(feature = "avif-encode")]
        Format::Avif => {
            check_avif_size(w, h, AVIF_MAX_ENCODE_PIXELS)?;
            AvifEncoder::new_with_speed_quality(&mut out, AVIF_SPEED, q).write_image(
                rgba,
                w,
                h,
                ExtendedColorType::Rgba8,
            )
        }
        // Built without the encoder (the browser's main package): AVIF output lives in `image-forge-avif`.
        #[cfg(not(feature = "avif-encode"))]
        Format::Avif => {
            return Err(ForgeError::Unsupported {
                format: Format::Avif,
                write: true,
            });
        }
        Format::Gif => GifEncoder::new_with_speed(&mut out, GIF_SPEED).write_image(
            rgba,
            w,
            h,
            ExtendedColorType::Rgba8,
        ),
        Format::Bmp => BmpEncoder::new(&mut out).write_image(rgba, w, h, ExtendedColorType::Rgba8),
        Format::Ico => IcoEncoder::new(&mut out).write_image(rgba, w, h, ExtendedColorType::Rgba8),
        Format::Tiff => TiffEncoder::new(Cursor::new(&mut out)).write_image(
            rgba,
            w,
            h,
            ExtendedColorType::Rgba8,
        ),
        Format::Tga => TgaEncoder::new(&mut out)
            .write_image(rgba, w, h, ExtendedColorType::Rgba8)
            .map(|()| out.extend_from_slice(TGA_FOOTER)),
        Format::Qoi => QoiEncoder::new(&mut out).write_image(rgba, w, h, ExtendedColorType::Rgba8),
        Format::Svg => {
            return Err(ForgeError::Unsupported {
                format: Format::Svg,
                write: true,
            });
        }
    };
    r.map_err(encode_error)?;
    Ok(out)
}

/// `encode(&prepare(..)?, opts)`.
///
/// AVIF targets are refused with `Encode("image too large for avif")` when the output
/// would exceed `min(limits.max_pixels, AVIF_MAX_ENCODE_PIXELS)`; for raster input this is
/// decided from the header (and the resize box) before anything is decoded.
pub fn convert(bytes: &[u8], opts: &Options, limits: &Limits) -> Result<Vec<u8>, ForgeError> {
    // Built without the AVIF encoder: refuse before probing or decoding anything.
    #[cfg(not(feature = "avif-encode"))]
    if opts.target == Format::Avif {
        return Err(ForgeError::Unsupported {
            format: Format::Avif,
            write: true,
        });
    }
    let avif_cap = limits.max_pixels.min(AVIF_MAX_ENCODE_PIXELS);
    if opts.target == Format::Avif {
        let p = probe(bytes, limits)?;
        if p.format != Format::Svg {
            // A crop is the only edit that changes the pixel count: judge the cropped size. Rotation and flips keep
            // it (EXIF orientation may swap the sides, so the smaller of both fits is taken below anyway).
            let (pw, ph) = opts
                .recipe
                .as_ref()
                .map_or((p.width, p.height), |r| r.cropped_size(p.width, p.height));
            let (mw, mh) = target_box(opts);
            let area = |(w, h): (u32, u32)| u64::from(w) * u64::from(h);
            let a = area(fit(pw, ph, mw, mh)).min(area(fit(ph, pw, mw, mh)));
            if a > avif_cap {
                return Err(ForgeError::Encode("image too large for avif"));
            }
        }
    }
    if matches!(opts.target, Format::Png | Format::Tiff) {
        let p = probe(bytes, limits)?;
        if let Some(wide) = prepare_wide(bytes, opts, limits, p.format)? {
            return crate::wide::encode_wide(wide, opts.target);
        }
    }
    let img = prepare(bytes, opts, limits)?;
    if opts.target == Format::Avif {
        check_avif_size(img.width(), img.height(), avif_cap)?;
    }
    encode(&img, opts)
}
