//! 16-bit pixels: kept at 16 bits for PNG and TIFF output, dithered (never truncated) when the target is 8-bit.
//!
//! A 16-bit PNG or TIFF without an ICC profile is decoded to RGBA16 (grey sources are widened to RGBA), edited
//! and resized at 16 bits, and either written back as 16-bit PNG/TIFF or reduced to 8 bits with an ordered 4x4
//! dither so a smooth ramp does not turn into bands. Sources with an ICC profile, and images whose 16-bit
//! working buffers would not fit the budget below, take the ordinary 8-bit path.

use image::{DynamicImage, ImageBuffer, Rgba, RgbaImage};

use crate::{ForgeError, Format};

/// RGBA, 16 bits per channel.
pub type Rgba16Image = ImageBuffer<Rgba<u16>, Vec<u16>>;

/// Most bytes the 16-bit path may plan to hold at once (1.25 GiB): a 50 MP image (the converter's limit) fits.
/// The browser package's linear memory is capped at 2 GiB. The figure is a plan, not a measurement.
pub const MAX_WIDE_BYTES: u64 = 1_342_177_280;

/// Bytes planned for a `w` x `h` image at 16 bits: 24 per pixel. That covers the worst moment of the decode
/// (the decoder's own buffer, up to 6 bytes per pixel as RGB16, plus the RGBA16 copy, 8), a working or resized
/// copy (8) and slack for the encoder's output, which is at most the size of the pixels.
pub fn planned_bytes(w: u32, h: u32) -> u64 {
    u64::from(w) * u64::from(h) * 24
}

const BAYER4: [[f32; 4]; 4] = [
    [0.0, 8.0, 2.0, 10.0],
    [12.0, 4.0, 14.0, 6.0],
    [3.0, 11.0, 1.0, 9.0],
    [15.0, 7.0, 13.0, 5.0],
];

/// Reduce to 8 bits with an ordered 4x4 dither on the colour channels (alpha is rounded). The ends map exactly:
/// 0 stays 0 and 65535 stays 255.
pub fn dither_to_rgba8(img: &Rgba16Image) -> RgbaImage {
    let (w, h) = img.dimensions();
    let mut out = RgbaImage::new(w, h);
    for (x, y, p) in img.enumerate_pixels() {
        let t = (BAYER4[(y % 4) as usize][(x % 4) as usize] + 0.5) / 16.0;
        let q = |v: u16| ((f32::from(v) / 257.0 + t).floor()).min(255.0) as u8;
        out.put_pixel(
            x,
            y,
            Rgba([
                q(p.0[0]),
                q(p.0[1]),
                q(p.0[2]),
                ((f32::from(p.0[3]) / 257.0) + 0.5) as u8,
            ]),
        );
    }
    out
}

/// Encode at 16 bits. Only PNG and TIFF can hold them.
pub fn encode_wide(img: Rgba16Image, target: Format) -> Result<Vec<u8>, ForgeError> {
    let dynimg = DynamicImage::ImageRgba16(img); // moved, not cloned: the encoder reads the buffer in place
    let fail = |_| ForgeError::Encode("encoder failed");
    match target {
        Format::Png => {
            let mut out = Vec::new();
            dynimg
                .write_with_encoder(image::codecs::png::PngEncoder::new(&mut out))
                .map_err(fail)?;
            Ok(out)
        }
        Format::Tiff => {
            let mut out = std::io::Cursor::new(Vec::new());
            dynimg
                .write_with_encoder(image::codecs::tiff::TiffEncoder::new(&mut out))
                .map_err(fail)?;
            Ok(out.into_inner())
        }
        _ => Err(ForgeError::Unsupported {
            format: target,
            write: true,
        }),
    }
}
