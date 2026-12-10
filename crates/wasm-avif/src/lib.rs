//! AVIF output for the browser: `encodeAvif(rgba, width, height, quality)`.
//!
//! The pixels come from the main package (`prepare` / `prepareRgba`: decoded, oriented, colour-managed and
//! resized), so this package holds nothing but the encoder. Every error is one of the fixed codes of the main
//! package (`too_many_pixels`, `too_large` when memory cannot be reserved, `corrupt`, `encode_failed`); no encoder text crosses the boundary.
#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use image_forge_core::{AVIF_MAX_ENCODE_PIXELS, ForgeError, Format, Limits, Options};

#[cfg(target_arch = "wasm32")]
mod wasm;

/// Every failure is one of these fixed codes.
pub type Code = &'static str;

/// Checks `len` against `width * height * 4` and the pixel limits BEFORE any pixel is copied into wasm memory.
pub fn check_len(len: u64, width: u32, height: u32) -> Result<(), Code> {
    let limits = Limits::default();
    let pixels = u64::from(width) * u64::from(height);
    if pixels == 0 {
        return Err(ForgeError::Corrupt("image has no pixels").code());
    }
    if pixels > limits.max_pixels {
        return Err(ForgeError::TooManyPixels { pixels }.code());
    }
    if pixels > AVIF_MAX_ENCODE_PIXELS {
        return Err(ForgeError::Encode("image too large for avif").code());
    }
    if len != pixels * 4 {
        return Err(ForgeError::Corrupt("pixel buffer length mismatch").code());
    }
    Ok(())
}

/// Encodes straight-alpha RGBA8 pixels as AVIF (speed 6), `quality` clamped to 1..=100.
pub fn encode_avif(rgba: Vec<u8>, width: u32, height: u32, quality: u8) -> Result<Vec<u8>, Code> {
    check_len(rgba.len() as u64, width, height)?;
    let opts = Options {
        target: Format::Avif,
        quality: quality.clamp(1, 100),
        ..Options::default()
    };
    let img = image_forge_core::prepare_rgba(rgba, width, height, &opts, &Limits::default())
        .map_err(|e| e.code())?;
    image_forge_core::encode(&img, &opts).map_err(|e| e.code())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_len_validates_before_copying() {
        assert_eq!(check_len(64, 4, 4), Ok(()));
        assert_eq!(check_len(63, 4, 4), Err("corrupt"));
        assert_eq!(check_len(65, 4, 4), Err("corrupt"));
        assert_eq!(check_len(0, 0, 4), Err("corrupt"));
        assert_eq!(check_len(0, 4, 0), Err("corrupt"));
        assert_eq!(check_len(16, 100_000, 100_000), Err("too_many_pixels"));
        assert_eq!(check_len(16, u32::MAX, u32::MAX), Err("too_many_pixels"));
    }

    #[test]
    fn check_len_refuses_what_the_avif_encoder_would_refuse() {
        // 17 MP is within the converter's 50 MP limit but above the AVIF encode cap (16 MP)
        let (w, h) = (4250u32, 4000u32);
        assert!(u64::from(w) * u64::from(h) > AVIF_MAX_ENCODE_PIXELS);
        assert_eq!(
            check_len(u64::from(w) * u64::from(h) * 4, w, h),
            Err("encode_failed")
        );
        assert_eq!(
            check_len(0, w, h),
            Err("encode_failed"),
            "size is judged before the length"
        );
    }

    fn pixels(w: u32, h: u32) -> Vec<u8> {
        (0..w * h * 4).map(|i| (i * 7 % 251) as u8).collect()
    }

    #[test]
    fn encodes_a_real_avif_file() {
        let out = encode_avif(pixels(16, 16), 16, 16, 80).expect("encode");
        assert_eq!(&out[4..8], b"ftyp");
        assert!(out[8..32].windows(4).any(|w| w == b"avif"));
    }

    #[test]
    fn quality_is_clamped_not_rejected() {
        assert!(encode_avif(pixels(8, 8), 8, 8, 0).is_ok());
        assert!(encode_avif(pixels(8, 8), 8, 8, 255).is_ok());
    }

    #[test]
    fn wrong_buffer_length_is_corrupt() {
        assert_eq!(encode_avif(vec![0; 10], 4, 4, 80), Err("corrupt"));
    }
}
