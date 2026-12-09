//! Target-size encoding: a quality found by binary search whose output fits a byte budget. Encoder output size is
//! assumed to grow with quality (true for the JPEG encoder in practice); a locally non-monotonic encoder can make the
//! result a little lower than the true maximum, never larger than the budget.

use image::RgbaImage;

use crate::{ForgeError, Format, Options, encode};

/// Highest number of encodes one search may spend.
pub const MAX_TARGET_ENCODES: u32 = 8;

/// Outcome of a target-size search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Targeted {
    pub bytes: Vec<u8>,
    /// Quality (1..=100) the bytes were encoded with.
    pub quality: u8,
    /// `false` when even quality 1 is over the budget: `bytes` is then the smallest result.
    pub reached: bool,
}

/// Binary search over quality 1..=100 with the given encoder. At most [`MAX_TARGET_ENCODES`] calls.
pub(crate) fn search(
    mut encode_at: impl FnMut(u8) -> Result<Vec<u8>, ForgeError>,
    target_bytes: usize,
) -> Result<Targeted, ForgeError> {
    let (mut lo, mut hi) = (1u8, 100u8);
    let mut best: Option<(u8, Vec<u8>)> = None;
    let mut smallest: Option<(u8, Vec<u8>)> = None;
    while lo <= hi {
        let q = lo + (hi - lo) / 2;
        let out = encode_at(q)?;
        if out.len() <= target_bytes {
            // fits: try a higher quality
            best = Some((q, out));
            lo = q + 1;
        } else {
            if smallest.as_ref().is_none_or(|(_, s)| out.len() < s.len()) {
                smallest = Some((q, out));
            }
            if q == 1 {
                break;
            }
            hi = q - 1;
        }
    }
    if let Some((quality, bytes)) = best {
        return Ok(Targeted {
            bytes,
            quality,
            reached: true,
        });
    }
    // nothing fits: quality 1 was probed last (the loop only ends there), so `smallest` is its output; the
    // fallback encode below is only a safety net and would be the 8th encode at most
    let (quality, bytes) = match smallest {
        Some((1, bytes)) => (1, bytes),
        _ => (1, encode_at(1)?),
    };
    Ok(Targeted {
        bytes,
        quality,
        reached: false,
    })
}

/// JPEG at the highest quality that fits `target_bytes` (`opts.quality` is ignored).
/// Other targets are refused: WebP's lossy encoder lives in the browser and has its own search there.
pub fn encode_to_target(
    img: &RgbaImage,
    opts: &Options,
    target_bytes: usize,
) -> Result<Targeted, ForgeError> {
    if opts.target != Format::Jpeg {
        return Err(ForgeError::Unsupported {
            format: opts.target,
            write: true,
        });
    }
    search(
        |q| {
            let o = Options {
                quality: q,
                ..opts.clone()
            };
            encode(img, &o)
        },
        target_bytes,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Output size grows with quality, like a real lossy encoder: 100 bytes per quality step.
    fn encoder(
        counter: &std::cell::Cell<u32>,
    ) -> impl FnMut(u8) -> Result<Vec<u8>, ForgeError> + '_ {
        move |q| {
            counter.set(counter.get() + 1);
            Ok(vec![0u8; usize::from(q) * 100])
        }
    }

    #[test]
    fn picks_the_highest_quality_that_fits() {
        let n = std::cell::Cell::new(0);
        let r = search(encoder(&n), 5_050).unwrap();
        assert_eq!((r.quality, r.reached, r.bytes.len()), (50, true, 5_000));
        let r = search(encoder(&n), 5_000).unwrap();
        assert_eq!(r.quality, 50);
        let r = search(encoder(&n), 4_999).unwrap();
        assert_eq!(r.quality, 49);
    }

    #[test]
    fn a_generous_budget_gets_quality_100() {
        let n = std::cell::Cell::new(0);
        let r = search(encoder(&n), 1_000_000).unwrap();
        assert_eq!((r.quality, r.reached), (100, true));
    }

    #[test]
    fn an_impossible_budget_returns_the_smallest_result_and_says_so() {
        let n = std::cell::Cell::new(0);
        let r = search(encoder(&n), 50).unwrap();
        assert_eq!((r.quality, r.reached, r.bytes.len()), (1, false, 100));
    }

    #[test]
    fn never_more_than_eight_encodes() {
        for budget in [0usize, 50, 100, 101, 2_500, 5_000, 9_999, 10_000, 50_000] {
            let n = std::cell::Cell::new(0);
            let _ = search(encoder(&n), budget).unwrap();
            assert!(
                n.get() <= MAX_TARGET_ENCODES,
                "budget {budget}: {} encodes",
                n.get()
            );
        }
    }

    #[test]
    fn an_encoder_error_stops_the_search() {
        let r = search(|_| Err(ForgeError::Encode("boom")), 100);
        assert_eq!(r, Err(ForgeError::Encode("boom")));
    }

    #[test]
    fn a_real_jpeg_search_respects_the_budget_and_other_targets_are_refused() {
        let mut img = RgbaImage::new(96, 96);
        let mut seed = 7u32;
        for p in img.pixels_mut() {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            *p = image::Rgba([(seed >> 16) as u8, (seed >> 8) as u8, seed as u8, 255]);
        }
        let opts = Options {
            target: Format::Jpeg,
            ..Options::default()
        };
        let big = encode_to_target(&img, &opts, usize::MAX).unwrap();
        assert!(big.reached && big.quality == 100);
        let budget = big.bytes.len() / 3;
        let fit = encode_to_target(&img, &opts, budget).unwrap();
        assert!(fit.reached && fit.bytes.len() <= budget && fit.quality < 100);
        assert_eq!(&fit.bytes[..3], &[0xff, 0xd8, 0xff]);
        let png = Options {
            target: Format::Png,
            ..Options::default()
        };
        assert!(matches!(
            encode_to_target(&img, &png, 1_000),
            Err(ForgeError::Unsupported { .. })
        ));
    }
}
