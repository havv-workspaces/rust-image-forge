//! Cut-out masks: a model's low-resolution mask becomes the alpha channel of the full-size image.
//!
//! The pixels stay straight alpha (RGB is never touched), so a soft edge does not darken: there is no
//! premultiplication to undo. An image that already has transparency keeps it: the new alpha is the old
//! alpha times the mask.

use crate::ForgeError;

/// Largest feather radius in pixels (two box passes of this radius).
pub const MAX_FEATHER: u32 = 64;

/// Direct slice indexing below is safe by construction: every length is checked against the declared sizes at the
/// top of [`apply_mask`] and the helpers only visit indices inside those sizes. A mask LARGER than the image is
/// sampled bilinearly (2x2 neighbours), not area-averaged: models return masks at or below the photo's size.
///
/// Alpha of `rgba` (straight, 8-bit, `width * height * 4` bytes) multiplied by `mask` (8-bit,
/// `mask_w * mask_h` bytes, 255 = keep) after the mask is upsampled to the image size with bilinear
/// filtering and, when `feather` is not 0, softened by a box blur of that radius (clamped to [`MAX_FEATHER`]).
pub fn apply_mask(
    rgba: &[u8],
    width: u32,
    height: u32,
    mask: &[u8],
    mask_w: u32,
    mask_h: u32,
    feather: u32,
) -> Result<Vec<u8>, ForgeError> {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || mask_w == 0 || mask_h == 0 {
        return Err(ForgeError::Corrupt("empty image or mask"));
    }
    let pixels = w
        .checked_mul(h)
        .ok_or(ForgeError::Corrupt("image too large"))?;
    if rgba.len()
        != pixels
            .checked_mul(4)
            .ok_or(ForgeError::Corrupt("image too large"))?
    {
        return Err(ForgeError::Corrupt("pixel buffer length mismatch"));
    }
    let (mw, mh) = (mask_w as usize, mask_h as usize);
    if mask.len()
        != mw
            .checked_mul(mh)
            .ok_or(ForgeError::Corrupt("mask too large"))?
    {
        return Err(ForgeError::Corrupt("mask length mismatch"));
    }

    let mut plane = upsample(mask, mw, mh, w, h);
    let radius = feather.min(MAX_FEATHER) as usize;
    if radius > 0 {
        box_blur(&mut plane, w, h, radius);
        box_blur(&mut plane, w, h, radius);
    }

    let mut out = rgba.to_vec();
    for (px, m) in out.as_chunks_mut::<4>().0.iter_mut().zip(&plane) {
        // a * m / 255, rounded: exact for m = 255 (alpha unchanged) and m = 0
        px[3] = ((u32::from(px[3]) * u32::from(*m) + 127) / 255) as u8;
    }
    Ok(out)
}

/// Bilinear resize of an 8-bit plane, pixel centres aligned.
fn upsample(src: &[u8], sw: usize, sh: usize, dw: usize, dh: usize) -> Vec<u8> {
    if sw == dw && sh == dh {
        return src.to_vec();
    }
    // sample positions are the same for every row (columns) and every column (rows): compute them once
    let axis = |dst: usize, srcn: usize| -> Vec<(usize, usize, f32)> {
        (0..dst)
            .map(|d| {
                let pos = ((d as f32 + 0.5) * srcn as f32 / dst as f32 - 0.5)
                    .clamp(0.0, (srcn - 1) as f32);
                let i0 = pos.floor() as usize;
                let i1 = (i0 + 1).min(srcn - 1);
                (i0, i1, pos - i0 as f32)
            })
            .collect()
    };
    let xs = axis(dw, sw);
    let ys = axis(dh, sh);
    let mut out = Vec::with_capacity(dw * dh);
    for &(y0, y1, fy) in &ys {
        let (r0, r1) = (&src[y0 * sw..(y0 + 1) * sw], &src[y1 * sw..(y1 + 1) * sw]);
        for &(x0, x1, fx) in &xs {
            let top = f32::from(r0[x0]) * (1.0 - fx) + f32::from(r0[x1]) * fx;
            let bottom = f32::from(r1[x0]) * (1.0 - fx) + f32::from(r1[x1]) * fx;
            out.push((top * (1.0 - fy) + bottom * fy).round().clamp(0.0, 255.0) as u8);
        }
    }
    out
}

/// In-place separable box blur of an 8-bit plane; the window shrinks at the borders (no darkening there).
fn box_blur(plane: &mut [u8], w: usize, h: usize, radius: usize) {
    let mut tmp = vec![0u8; plane.len()];
    // horizontal
    for y in 0..h {
        let row = &plane[y * w..(y + 1) * w];
        blur_line(row, &mut tmp[y * w..(y + 1) * w], radius);
    }
    // vertical, through a column buffer
    let mut col = vec![0u8; h];
    let mut out = vec![0u8; h];
    for x in 0..w {
        for y in 0..h {
            col[y] = tmp[y * w + x];
        }
        blur_line(&col, &mut out, radius);
        for y in 0..h {
            plane[y * w + x] = out[y];
        }
    }
}

fn blur_line(src: &[u8], dst: &mut [u8], radius: usize) {
    let n = src.len();
    // prefix sums make every window O(1)
    let mut prefix = vec![0u32; n + 1];
    for i in 0..n {
        prefix[i + 1] = prefix[i] + u32::from(src[i]);
    }
    for (i, out) in dst.iter_mut().enumerate().take(n) {
        let lo = i.saturating_sub(radius);
        let hi = (i + radius + 1).min(n);
        let sum = prefix[hi] - prefix[lo];
        let count = (hi - lo) as u32;
        *out = ((sum + count / 2) / count) as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(w: u32, h: u32, alpha: impl Fn(u32, u32) -> u8) -> Vec<u8> {
        let mut v = Vec::new();
        for y in 0..h {
            for x in 0..w {
                v.extend_from_slice(&[(x * 7 % 256) as u8, (y * 11 % 256) as u8, 99, alpha(x, y)]);
            }
        }
        v
    }

    fn alphas(rgba: &[u8]) -> Vec<u8> {
        rgba.as_chunks::<4>().0.iter().map(|p| p[3]).collect()
    }

    #[test]
    fn an_all_255_mask_returns_the_input_alpha_whatever_it_was() {
        let img = image(5, 4, |x, y| (x * 40 + y * 3) as u8);
        let out = apply_mask(&img, 5, 4, &[255; 6], 3, 2, 0).unwrap();
        assert_eq!(out, img);
        let out = apply_mask(&img, 5, 4, &[255; 6], 3, 2, 5).unwrap();
        assert_eq!(out, img, "feathering a flat mask changes nothing");
    }

    #[test]
    fn an_all_0_mask_makes_everything_transparent_and_leaves_rgb_alone() {
        let img = image(4, 4, |_, _| 255);
        let out = apply_mask(&img, 4, 4, &[0; 4], 2, 2, 0).unwrap();
        assert!(alphas(&out).iter().all(|&a| a == 0));
        for (a, b) in img.as_chunks::<4>().0.iter().zip(out.as_chunks::<4>().0) {
            assert_eq!(
                &a[..3],
                &b[..3],
                "straight alpha: colour untouched, so no dark fringe"
            );
        }
    }

    #[test]
    fn existing_transparency_is_multiplied_not_replaced() {
        let img = image(2, 2, |_, _| 128);
        let out = apply_mask(&img, 2, 2, &[255, 255, 0, 255], 2, 2, 0).unwrap();
        assert_eq!(alphas(&out), vec![128, 128, 0, 128]);
        let half = apply_mask(&img, 2, 2, &[128; 4], 2, 2, 0).unwrap();
        assert_eq!(alphas(&half), vec![64; 4]);
    }

    #[test]
    fn a_mask_of_the_image_size_is_used_as_is() {
        let img = image(3, 1, |_, _| 255);
        let out = apply_mask(&img, 3, 1, &[0, 100, 255], 3, 1, 0).unwrap();
        assert_eq!(alphas(&out), vec![0, 100, 255]);
    }

    #[test]
    fn upsampling_is_bilinear_and_stays_in_the_mask_range() {
        // 2x1 mask 0..255 stretched to 8 pixels: a monotone ramp that starts at 0 and ends at 255
        let img = image(8, 1, |_, _| 255);
        let a = alphas(&apply_mask(&img, 8, 1, &[0, 255], 2, 1, 0).unwrap());
        assert_eq!(a[0], 0);
        assert_eq!(a[7], 255);
        assert!(a.windows(2).all(|p| p[0] <= p[1]), "{a:?}");
        assert!(a[3] > 0 && a[3] < 255 && a[4] > 0 && a[4] < 255, "{a:?}");
    }

    #[test]
    fn a_larger_mask_is_downsampled_without_reading_outside_it() {
        let img = image(2, 2, |_, _| 255);
        let mask: Vec<u8> = (0..16).map(|i| (i * 16) as u8).collect();
        let out = apply_mask(&img, 2, 2, &mask, 4, 4, 0).unwrap();
        assert_eq!(out.len(), 16);
    }

    #[test]
    fn feather_softens_a_hard_edge_without_leaving_the_range() {
        let img = image(20, 1, |_, _| 255);
        let step: Vec<u8> = (0..20).map(|x| if x < 10 { 0 } else { 255 }).collect();
        let hard = alphas(&apply_mask(&img, 20, 1, &step, 20, 1, 0).unwrap());
        let soft = alphas(&apply_mask(&img, 20, 1, &step, 20, 1, 3).unwrap());
        assert_eq!(hard[9], 0);
        assert_eq!(hard[10], 255);
        assert!(soft[9] > 0 && soft[10] < 255, "{soft:?}");
        assert!(
            soft.windows(2).all(|p| p[0] <= p[1]),
            "a feathered step stays monotone: {soft:?}"
        );
        assert_eq!(soft[0], 0);
        assert_eq!(soft[19], 255);
    }

    #[test]
    fn a_huge_feather_is_clamped() {
        let img = image(10, 10, |_, _| 255);
        let out = apply_mask(&img, 10, 10, &[255; 100], 10, 10, u32::MAX).unwrap();
        assert_eq!(out, img);
    }

    #[test]
    fn bad_sizes_are_corrupt_not_a_panic() {
        let img = image(4, 4, |_, _| 255);
        assert_eq!(
            apply_mask(&img, 4, 4, &[0; 3], 2, 2, 0).unwrap_err().code(),
            "corrupt"
        );
        assert_eq!(
            apply_mask(&img[..10], 4, 4, &[0; 4], 2, 2, 0)
                .unwrap_err()
                .code(),
            "corrupt"
        );
        assert_eq!(
            apply_mask(&img, 0, 4, &[0; 4], 2, 2, 0).unwrap_err().code(),
            "corrupt"
        );
        assert_eq!(
            apply_mask(&img, 4, 4, &[], 0, 2, 0).unwrap_err().code(),
            "corrupt"
        );
        assert_eq!(
            apply_mask(&img, u32::MAX, u32::MAX, &[0; 4], 2, 2, 0)
                .unwrap_err()
                .code(),
            "corrupt"
        );
    }
}
