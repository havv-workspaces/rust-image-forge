//! Lanczos3 downscaling with O(row) scratch memory.
//!
//! `image::imageops::resize` builds a full-size `Rgba32F` intermediate (16 bytes per pixel
//! of `src_w x dst_h`), which for a 50 MP photo means about a gigabyte. This resizer
//! streams instead: each source row is premultiplied into one f32 row, resampled
//! horizontally into one f32 row of the destination width, and scattered into a small
//! ring of vertical accumulators (at most about 8 rows: the Lanczos3 support covers six
//! source rows per destination row step). A destination row is finished, unpremultiplied
//! and written as soon as its last source row has been seen. Extra memory is therefore
//! the destination buffer plus about `16 * (src_w + 9 * dst_w)` bytes.
//!
//! Resampling runs on premultiplied alpha, so fully transparent pixels do not bleed their
//! colour into visible neighbours. Kernel weights come from a lookup table and are
//! normalised per output pixel.

use image::RgbaImage;

use crate::wide::Rgba16Image;

use crate::ForgeError;
use crate::probe::corrupt;

const LOBES: f64 = 3.0;
/// Kernel samples per unit distance.
const TABLE_RES: f64 = 1024.0;

fn lanczos3(x: f64) -> f64 {
    if x == 0.0 {
        return 1.0;
    }
    if x.abs() >= LOBES {
        return 0.0;
    }
    let px = std::f64::consts::PI * x;
    LOBES * px.sin() * (px / LOBES).sin() / (px * px)
}

struct Kernel {
    table: Vec<f32>,
}

impl Kernel {
    fn new() -> Self {
        let n = (LOBES * TABLE_RES) as usize + 1;
        let table = (0..n)
            .map(|i| lanczos3(i as f64 / TABLE_RES) as f32)
            .collect();
        Self { table }
    }

    /// Weight at `dist` (already divided by the filter scale).
    fn at(&self, dist: f64) -> f32 {
        let i = (dist.abs() * TABLE_RES) as usize;
        self.table.get(i).copied().unwrap_or(0.0)
    }
}

/// One axis: maps destination index -> source window and weights.
struct Axis {
    scale: f64,
    inv: f64,
    support: f64,
    src: usize,
}

impl Axis {
    fn new(src: u32, dst: u32) -> Self {
        let scale = f64::from(src) / f64::from(dst.max(1));
        let filter_scale = scale.max(1.0);
        Self {
            scale,
            inv: 1.0 / filter_scale,
            support: LOBES * filter_scale,
            src: src as usize,
        }
    }

    fn center(&self, i: usize) -> f64 {
        (i as f64 + 0.5) * self.scale
    }

    /// Source window `[lo, hi)` for destination index `i`; never empty.
    fn window(&self, i: usize) -> (usize, usize) {
        let c = self.center(i);
        let lo = (c - self.support).floor().max(0.0) as usize;
        let hi = ((c + self.support).ceil().max(0.0) as usize).min(self.src);
        if lo < hi {
            (lo, hi)
        } else {
            let n = (c as usize).min(self.src.saturating_sub(1));
            (n, n.saturating_add(1))
        }
    }

    fn weight(&self, k: &Kernel, i: usize, j: usize) -> f32 {
        k.at((j as f64 + 0.5 - self.center(i)) * self.inv)
    }
}

/// A channel type the resizer works on: 8 or 16 bits.
trait Sample: Copy {
    const ZERO: Self;
    const MAX: f32;
    fn to_f32(self) -> f32;
    /// `v` is already rounded and clamped to `0..=MAX`.
    fn from_f32(v: f32) -> Self;
}

impl Sample for u8 {
    const ZERO: Self = 0;
    const MAX: f32 = 255.0;
    fn to_f32(self) -> f32 {
        f32::from(self)
    }
    fn from_f32(v: f32) -> Self {
        v as u8
    }
}

impl Sample for u16 {
    const ZERO: Self = 0;
    const MAX: f32 = 65535.0;
    fn to_f32(self) -> f32 {
        f32::from(self)
    }
    fn from_f32(v: f32) -> Self {
        v as u16
    }
}

/// Lanczos3 resize of straight-alpha RGBA8 to `nw` x `nh` (callers never upscale).
pub(crate) fn lanczos3_rgba(src: &RgbaImage, nw: u32, nh: u32) -> Result<RgbaImage, ForgeError> {
    let (sw, sh) = src.dimensions();
    let out = resample(src.as_raw(), sw, sh, nw, nh)?;
    RgbaImage::from_raw(nw, nh, out).ok_or_else(|| corrupt("image buffer invalid"))
}

/// The same for straight-alpha RGBA16 (premultiplied while resampling, memory O(row) like the 8-bit one).
pub(crate) fn lanczos3_rgba16(
    src: &Rgba16Image,
    nw: u32,
    nh: u32,
) -> Result<Rgba16Image, ForgeError> {
    let (sw, sh) = src.dimensions();
    let out = resample(src.as_raw(), sw, sh, nw, nh)?;
    Rgba16Image::from_raw(nw, nh, out).ok_or_else(|| corrupt("image buffer invalid"))
}

fn resample<S: Sample>(
    src_raw: &[S],
    sw: u32,
    sh: u32,
    nw: u32,
    nh: u32,
) -> Result<Vec<S>, ForgeError> {
    if (nw, nh) == (sw, sh) {
        return Ok(src_raw.to_vec());
    }
    if nw == 0 || nh == 0 || sw == 0 || sh == 0 {
        return Err(corrupt("image has a zero dimension"));
    }
    let too_big = || ForgeError::TooManyPixels {
        pixels: u64::from(nw) * u64::from(nh),
    };
    let (sw_us, dw) = (sw as usize, nw as usize);
    let src_row_len = sw_us.checked_mul(4).ok_or_else(too_big)?;
    let dst_row_len = dw.checked_mul(4).ok_or_else(too_big)?;
    let dst_len = dst_row_len.checked_mul(nh as usize).ok_or_else(too_big)?;
    let mut out = vec![S::ZERO; dst_len];

    let kernel = Kernel::new();
    let hx = Axis::new(sw, nw);
    let vy = Axis::new(sh, nh);
    let hwin: Vec<(usize, usize)> = (0..dw).map(|x| hx.window(x)).collect();

    // Ring of vertical accumulators: slot = y % ring.
    let ring = ((2.0 * vy.support / vy.scale.max(1e-9)).ceil() as usize)
        .saturating_add(3)
        .min(nh as usize)
        .max(1);
    let mut acc = vec![0f32; ring.checked_mul(dst_row_len).ok_or_else(too_big)?];
    let mut acc_w = vec![0f32; ring];
    let mut pre = vec![0f32; src_row_len];
    let mut hrow = vec![0f32; dst_row_len];

    let mut first_open = 0usize; // first destination row not yet finished
    let mut next_start = 0usize; // first destination row whose accumulation has not started
    for r in 0..sh as usize {
        // premultiply source row r
        let row = r
            .checked_mul(src_row_len)
            .and_then(|o| src_raw.get(o..o.checked_add(src_row_len)?))
            .ok_or_else(|| corrupt("image buffer invalid"))?;
        for (p, s) in pre
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(row.as_chunks::<4>().0)
        {
            let a = s[3].to_f32() / S::MAX;
            *p = [
                s[0].to_f32() * a,
                s[1].to_f32() * a,
                s[2].to_f32() * a,
                s[3].to_f32(),
            ];
        }
        // horizontal pass into hrow
        let pre_px = pre.as_chunks::<4>().0;
        for (x, (h, &(lo, hi))) in hrow
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(&hwin)
            .enumerate()
        {
            let mut sum = [0f32; 4];
            let mut wsum = 0f32;
            for (j, p) in pre_px.get(lo..hi).unwrap_or_default().iter().enumerate() {
                let w = hx.weight(&kernel, x, lo + j);
                wsum += w;
                for (s, v) in sum.iter_mut().zip(p) {
                    *s += w * v;
                }
            }
            let norm = if wsum.abs() > f32::EPSILON {
                1.0 / wsum
            } else {
                0.0
            };
            *h = sum.map(|s| s * norm);
        }
        // open destination rows whose window starts at or before r
        while next_start < nh as usize && vy.window(next_start).0 <= r {
            let slot = next_start % ring;
            if let Some(a) = acc.get_mut(slot * dst_row_len..(slot + 1) * dst_row_len) {
                a.fill(0.0);
            }
            if let Some(w) = acc_w.get_mut(slot) {
                *w = 0.0;
            }
            next_start += 1;
        }
        // scatter into every open row whose window contains r
        for y in first_open..next_start {
            let (lo, hi) = vy.window(y);
            if r < lo || r >= hi {
                continue;
            }
            let w = vy.weight(&kernel, y, r);
            let slot = y % ring;
            if let Some(a) = acc.get_mut(slot * dst_row_len..(slot + 1) * dst_row_len) {
                for (d, s) in a.iter_mut().zip(&hrow) {
                    *d += w * s;
                }
            }
            if let Some(ws) = acc_w.get_mut(slot) {
                *ws += w;
            }
        }
        // finish rows whose window ends at r (or at the last source row)
        while first_open < next_start {
            let (_, hi) = vy.window(first_open);
            if hi > r + 1 && r + 1 < sh as usize {
                break;
            }
            let slot = first_open % ring;
            let wsum = acc_w.get(slot).copied().unwrap_or(0.0);
            let norm = if wsum.abs() > f32::EPSILON {
                1.0 / wsum
            } else {
                0.0
            };
            let a = acc
                .get(slot * dst_row_len..(slot + 1) * dst_row_len)
                .unwrap_or_default();
            let dst = first_open
                .checked_mul(dst_row_len)
                .and_then(|o| out.get_mut(o..o.checked_add(dst_row_len)?))
                .ok_or_else(|| corrupt("image buffer invalid"))?;
            for (d, s) in dst
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(a.as_chunks::<4>().0)
            {
                let alpha = (s[3] * norm).clamp(0.0, S::MAX);
                *d = if alpha < 0.5 {
                    [S::ZERO; 4]
                } else {
                    let k = S::MAX / alpha;
                    let c = |v: f32| S::from_f32((v * norm * k).round().clamp(0.0, S::MAX));
                    [c(s[0]), c(s[1]), c(s[2]), S::from_f32(alpha.round())]
                };
            }
            first_open += 1;
        }
    }
    Ok(out)
}
