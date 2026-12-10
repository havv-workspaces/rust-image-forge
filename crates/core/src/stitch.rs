//! Putting tiles back together after a per-tile model (upscaling): each padded tile's output is cropped to its
//! core and written at the tile's place in the destination. The padding gave the model context at the seams and
//! is discarded, so tiles never blend and a constant image stays constant.
//!
//! The model scale (`src_scale`, 4 for Real-ESRGAN) may be larger than the wanted scale (`dst_scale`, 2 for a 2x
//! request): the tile is then averaged down by whole blocks (an area filter) while it is written.

use shared_tiles::Tile;

use crate::ForgeError;

/// Largest model or output scale accepted (Real-ESRGAN is 4): bounds the averaging block and every product below.
pub const MAX_SCALE: u32 = 16;

/// Writes the core of `tile_rgba` (the model output for the padded tile: `(pad_l + w + pad_r) * src_scale` by
/// `(pad_t + h + pad_b) * src_scale` pixels, straight RGBA8) into `dst` (`dst_w * dst_h * 4` bytes) at
/// `(tile.x * dst_scale, tile.y * dst_scale)`.
pub fn stitch_tile(
    dst: &mut [u8],
    dst_w: u32,
    dst_h: u32,
    tile_rgba: &[u8],
    tile: &Tile,
    src_scale: u32,
    dst_scale: u32,
) -> Result<(), ForgeError> {
    if src_scale == 0
        || dst_scale == 0
        || src_scale < dst_scale
        || !src_scale.is_multiple_of(dst_scale)
    {
        return Err(ForgeError::Corrupt(
            "scales must divide: model scale is a multiple of the output scale",
        ));
    }
    let factor = (src_scale / dst_scale) as usize;
    let (ss, ds) = (src_scale as usize, dst_scale as usize);
    let (dw, dh) = (dst_w as usize, dst_h as usize);
    if dst.len()
        != dw
            .checked_mul(dh)
            .and_then(|n| n.checked_mul(4))
            .ok_or(ForgeError::Corrupt("image too large"))?
    {
        return Err(ForgeError::Corrupt("destination length mismatch"));
    }
    let (tx, ty, tw, th) = (
        tile.x as usize,
        tile.y as usize,
        tile.w as usize,
        tile.h as usize,
    );
    let (pl, pt, pr, pb) = (
        tile.pad_l as usize,
        tile.pad_t as usize,
        tile.pad_r as usize,
        tile.pad_b as usize,
    );
    if tw == 0 || th == 0 {
        return Err(ForgeError::Corrupt("empty tile"));
    }
    let src_w = (pl + tw + pr)
        .checked_mul(ss)
        .ok_or(ForgeError::Corrupt("tile too large"))?;
    let src_h = (pt + th + pb)
        .checked_mul(ss)
        .ok_or(ForgeError::Corrupt("tile too large"))?;
    if tile_rgba.len()
        != src_w
            .checked_mul(src_h)
            .and_then(|n| n.checked_mul(4))
            .ok_or(ForgeError::Corrupt("tile too large"))?
    {
        return Err(ForgeError::Corrupt("tile length mismatch"));
    }
    // the core must lie inside the destination
    if (tx + tw).checked_mul(ds).is_none_or(|e| e > dw)
        || (ty + th).checked_mul(ds).is_none_or(|e| e > dh)
    {
        return Err(ForgeError::Corrupt("tile outside the destination"));
    }

    // `factor <= MAX_SCALE`, so the block holds at most 256 pixels
    let count = (factor * factor) as u32;
    for oy in 0..th * ds {
        for ox in 0..tw * ds {
            let mut sum = [0u32; 4];
            for fy in 0..factor {
                let sy = pt * ss + oy * factor + fy;
                for fx in 0..factor {
                    let sx = pl * ss + ox * factor + fx;
                    let i = (sy * src_w + sx) * 4;
                    for c in 0..4 {
                        sum[c] += u32::from(tile_rgba[i + c]);
                    }
                }
            }
            let o = ((ty * ds + oy) * dw + tx * ds + ox) * 4;
            for c in 0..4 {
                dst[o + c] = ((sum[c] + count / 2) / count) as u8;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(w: u32, h: u32) -> Vec<u8> {
        let mut v = Vec::new();
        for y in 0..h {
            for x in 0..w {
                v.extend_from_slice(&[
                    (x * 5 % 251) as u8,
                    (y * 9 % 241) as u8,
                    ((x + y) * 3 % 239) as u8,
                    255,
                ]);
            }
        }
        v
    }

    /// What a perfect "upscaler" returns: each pixel repeated `scale` times in both directions.
    fn nearest(rgba: &[u8], w: usize, h: usize, scale: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(w * h * scale * scale * 4);
        for y in 0..h * scale {
            for x in 0..w * scale {
                let i = ((y / scale) * w + x / scale) * 4;
                out.extend_from_slice(&rgba[i..i + 4]);
            }
        }
        out
    }

    /// The padded input region of `t`, upscaled by `scale` as the model would.
    fn model_output(src: &[u8], w: usize, t: &Tile, scale: usize) -> Vec<u8> {
        let (x0, y0) = (
            t.x as usize - t.pad_l as usize,
            t.y as usize - t.pad_t as usize,
        );
        let (tw, th) = (
            (t.pad_l + t.w + t.pad_r) as usize,
            (t.pad_t + t.h + t.pad_b) as usize,
        );
        let mut region = Vec::new();
        for y in 0..th {
            let i = ((y0 + y) * w + x0) * 4;
            region.extend_from_slice(&src[i..i + tw * 4]);
        }
        nearest(&region, tw, th, scale)
    }

    fn stitch_all(
        src: &[u8],
        w: u32,
        h: u32,
        tile: u32,
        overlap: u32,
        src_scale: u32,
        dst_scale: u32,
    ) -> Vec<u8> {
        let mut dst = vec![0u8; (w * dst_scale * h * dst_scale * 4) as usize];
        for t in shared_tiles::plan(w, h, tile, overlap) {
            let out = model_output(src, w as usize, &t, src_scale as usize);
            stitch_tile(
                &mut dst,
                w * dst_scale,
                h * dst_scale,
                &out,
                &t,
                src_scale,
                dst_scale,
            )
            .unwrap();
        }
        dst
    }

    #[test]
    fn a_constant_image_stays_constant() {
        let (w, h) = (50u32, 37u32);
        let src: Vec<u8> = (0..w * h).flat_map(|_| [10u8, 200, 30, 255]).collect();
        let out = stitch_all(&src, w, h, 16, 4, 4, 4);
        assert!(
            out.as_chunks::<4>()
                .0
                .iter()
                .all(|p| *p == [10, 200, 30, 255])
        );
    }

    #[test]
    fn tiles_put_back_equal_the_whole_image_upscaled() {
        let (w, h) = (70u32, 45u32);
        let src = source(w, h);
        for (tile, overlap) in [(16, 4), (32, 8), (100, 8), (16, 0)] {
            let got = stitch_all(&src, w, h, tile, overlap, 4, 4);
            assert_eq!(
                got,
                nearest(&src, w as usize, h as usize, 4),
                "tile {tile} overlap {overlap}"
            );
        }
    }

    #[test]
    fn a_4x_model_can_produce_a_2x_result_by_area_averaging() {
        let (w, h) = (33u32, 20u32);
        let src = source(w, h);
        let got = stitch_all(&src, w, h, 16, 4, 4, 2);
        assert_eq!(got, nearest(&src, w as usize, h as usize, 2));
    }

    #[test]
    fn averaging_blocks_rounds_to_nearest() {
        // one 1x1 core tile at 2x model scale with four different values, written at 1x
        let t = Tile {
            x: 0,
            y: 0,
            w: 1,
            h: 1,
            pad_l: 0,
            pad_t: 0,
            pad_r: 0,
            pad_b: 0,
        };
        let tile = [0u8, 0, 0, 255, 1, 1, 1, 255, 1, 1, 1, 255, 1, 1, 1, 255];
        let mut dst = [0u8; 4];
        stitch_tile(&mut dst, 1, 1, &tile, &t, 2, 1).unwrap();
        assert_eq!(dst, [1, 1, 1, 255], "3/4 rounds up");
    }

    #[test]
    fn bad_input_is_corrupt_not_a_panic() {
        let t = Tile {
            x: 0,
            y: 0,
            w: 2,
            h: 2,
            pad_l: 0,
            pad_t: 0,
            pad_r: 0,
            pad_b: 0,
        };
        let tile = vec![0u8; 2 * 2 * 4];
        let mut dst = vec![0u8; 2 * 2 * 4];
        let ok = |r: Result<(), ForgeError>| r.unwrap_err().code() == "corrupt";
        assert!(
            ok(stitch_tile(&mut dst, 2, 2, &tile[..15], &t, 1, 1)),
            "tile length"
        );
        assert!(
            ok(stitch_tile(&mut dst[..15].to_vec(), 2, 2, &tile, &t, 1, 1)),
            "dst length"
        );
        assert!(
            ok(stitch_tile(&mut dst, 2, 2, &tile, &t, 3, 2)),
            "scales that do not divide"
        );
        assert!(
            ok(stitch_tile(&mut dst, 2, 2, &tile, &t, 0, 0)),
            "zero scale"
        );
        assert!(
            ok(stitch_tile(&mut dst, 2, 2, &tile, &t, 1, 2)),
            "model scale below output scale"
        );
        let outside = Tile { x: 1, ..t };
        assert!(
            ok(stitch_tile(&mut dst, 2, 2, &tile, &outside, 1, 1)),
            "core outside"
        );
        let empty = Tile { w: 0, ..t };
        assert!(
            ok(stitch_tile(&mut dst, 2, 2, &[], &empty, 1, 1)),
            "empty tile"
        );
        let huge = Tile { x: u32::MAX, ..t };
        assert!(
            ok(stitch_tile(&mut dst, 2, 2, &tile, &huge, 1, 1)),
            "overflowing position"
        );
    }
}
