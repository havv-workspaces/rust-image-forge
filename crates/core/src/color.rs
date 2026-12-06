//! Embedded ICC profile -> sRGB with `qcms` (pure Rust, builds for wasm32).

use image::RgbaImage;

/// Profiles larger than this are ignored (treated as sRGB). Real display profiles are a
/// few KiB; qcms itself refuses anything from 4 MiB.
pub(crate) const MAX_ICC_BYTES: usize = 1 << 20;

/// Convert `img` from the colour space described by `icc` to sRGB, in place.
///
/// Missing, oversized, unparsable or non-RGB profiles (CMYK, grey, LUT-based v4 profiles
/// that qcms rejects without its `iccv4-enabled` feature) leave the pixels untouched, i.e.
/// the input is treated as sRGB. Alpha is preserved.
pub(crate) fn to_srgb(mut img: RgbaImage, icc: Option<Vec<u8>>) -> RgbaImage {
    let Some(icc) = icc.filter(|p| p.len() <= MAX_ICC_BYTES) else {
        return img;
    };
    let Some(src) = qcms::Profile::new_from_slice(&icc, false) else {
        return img;
    };
    let mut dst = qcms::Profile::new_sRGB();
    dst.precache_output_transform();
    let Some(t) = qcms::Transform::new(&src, &dst, qcms::DataType::RGBA8, qcms::Intent::default())
    else {
        return img;
    };
    // RGBA8 buffers are always a whole number of 4-byte pixels, so `apply` cannot panic.
    t.apply(&mut img);
    img
}
