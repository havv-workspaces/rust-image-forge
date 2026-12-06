#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "fixtures.rs"]
mod fixtures;

use std::time::{Duration, Instant};

use image_forge_core::{ForgeError, Format, Limits, Probe, probe, sniff};

fn lim() -> Limits {
    Limits::default()
}

#[test]
fn defaults_match_spec() {
    let l = Limits::default();
    assert_eq!(l.max_bytes, 52_428_800);
    assert_eq!(l.max_pixels, 50_000_000);
}

#[test]
fn sniff_ignores_extension() {
    // There is no filename input at all: PNG bytes are PNG regardless of any ".jpg" name.
    assert_eq!(
        sniff(&fixtures::png(2, 2, [1, 2, 3, 255])),
        Some(Format::Png)
    );
}

#[test]
fn sniff_unknown_is_none() {
    assert_eq!(sniff(b"hello"), None);
    assert_eq!(sniff(b""), None);
}

#[test]
fn sniff_known_formats() {
    assert_eq!(sniff(&fixtures::jpeg(8, 8, 80)), Some(Format::Jpeg));
    assert_eq!(sniff(&fixtures::gif(4, 4, 1)), Some(Format::Gif));
    assert_eq!(sniff(&fixtures::avif_with_ispe(4, 4)), Some(Format::Avif));
    assert_eq!(
        sniff(&fixtures::webp_animated_header(4, 4)),
        Some(Format::WebP)
    );
    assert_eq!(sniff(b"BM\0\0\0\0"), Some(Format::Bmp));
    assert_eq!(sniff(b"II*\0abcd"), Some(Format::Tiff));
    assert_eq!(sniff(b"MM\0*abcd"), Some(Format::Tiff));
    assert_eq!(sniff(b"qoif\0\0\0\0"), Some(Format::Qoi));
    assert_eq!(sniff(b"P6\n1 1\n255\n"), Some(Format::Pnm));
    assert_eq!(sniff(b"\0\0\x01\0\x01\0"), Some(Format::Ico));
    assert_eq!(
        sniff(
            b"\xEF\xBB\xBF<?xml version=\"1.0\"?>\n  <svg xmlns=\"http://www.w3.org/2000/svg\"/>"
        ),
        Some(Format::Svg)
    );
}

#[test]
fn sniff_svg_requires_tag_in_first_kib() {
    let mut late = vec![b' '; 2000];
    late.extend_from_slice(b"<svg/>");
    assert_eq!(sniff(&late), None);
}

#[test]
fn probe_reads_dims() {
    let p = probe(&fixtures::png(64, 32, [0, 0, 0, 255]), &lim()).unwrap();
    assert_eq!(
        p,
        Probe {
            format: Format::Png,
            width: 64,
            height: 32,
            animated: false
        }
    );
}

#[test]
fn probe_reads_jpeg_dims() {
    let p = probe(&fixtures::jpeg(40, 20, 80), &lim()).unwrap();
    assert_eq!(
        (p.format, p.width, p.height, p.animated),
        (Format::Jpeg, 40, 20, false)
    );
}

#[test]
fn two_frame_gif_is_animated() {
    let p = probe(&fixtures::gif(8, 6, 2), &lim()).unwrap();
    assert_eq!((p.format, p.width, p.height), (Format::Gif, 8, 6));
    assert!(p.animated);
}

#[test]
fn one_frame_gif_is_not_animated() {
    assert!(!probe(&fixtures::gif(8, 6, 1), &lim()).unwrap().animated);
}

#[test]
fn apng_and_animated_webp_are_animated() {
    let p = probe(&fixtures::apng_header(5, 5), &lim()).unwrap();
    assert!(p.animated);
    let p = probe(&fixtures::webp_animated_header(7, 9), &lim()).unwrap();
    assert_eq!(
        (p.format, p.width, p.height, p.animated),
        (Format::WebP, 7, 9, true)
    );
}

#[test]
fn too_large_checked_first() {
    let png = fixtures::png(4, 4, [0, 0, 0, 255]);
    let l = Limits {
        max_bytes: 10,
        ..Limits::default()
    };
    assert_eq!(
        probe(&png, &l),
        Err(ForgeError::TooLarge {
            bytes: png.len() as u64
        })
    );
    // Even garbage that would be UnknownFormat is reported as too large first.
    assert_eq!(
        probe(&[0u8; 32], &l),
        Err(ForgeError::TooLarge { bytes: 32 })
    );
}

#[test]
fn unknown_format_is_reported() {
    assert_eq!(probe(b"hello", &lim()), Err(ForgeError::UnknownFormat));
}

#[test]
fn bomb_header_is_refused_before_decode() {
    let bomb = fixtures::png_with_header_dims(100_000, 100_000);
    let start = Instant::now();
    let r = probe(&bomb, &lim());
    let took = start.elapsed();
    assert_eq!(
        r,
        Err(ForgeError::TooManyPixels {
            pixels: 10_000_000_000
        })
    );
    assert!(took < Duration::from_millis(50), "took {took:?}");
}

#[test]
fn max_dimensions_do_not_overflow() {
    let bomb = fixtures::png_with_header_dims(u32::MAX >> 1, u32::MAX >> 1);
    let r = probe(&bomb, &lim());
    assert!(matches!(r, Err(ForgeError::TooManyPixels { .. })), "{r:?}");
}

#[test]
fn exactly_at_pixel_limit_is_allowed() {
    let l = Limits {
        max_pixels: 64 * 32,
        ..Limits::default()
    };
    assert!(probe(&fixtures::png(64, 32, [0, 0, 0, 255]), &l).is_ok());
    let l = Limits {
        max_pixels: 64 * 32 - 1,
        ..Limits::default()
    };
    assert_eq!(
        probe(&fixtures::png(64, 32, [0, 0, 0, 255]), &l),
        Err(ForgeError::TooManyPixels { pixels: 2048 })
    );
}

#[test]
fn truncated_png_header_is_corrupt_not_panic() {
    let png = fixtures::png(16, 16, [9, 9, 9, 255]);
    for cut in 0..40.min(png.len()) {
        let r = probe(&png[..cut], &lim());
        match r {
            Ok(_) => {}
            Err(ForgeError::Corrupt(m)) => assert!(m.chars().count() <= 120),
            Err(ForgeError::UnknownFormat) => assert!(cut < 8),
            Err(e) => panic!("cut {cut}: unexpected {e:?}"),
        }
    }
    assert!(matches!(
        probe(&png[..20], &lim()),
        Err(ForgeError::Corrupt(_))
    ));
}

#[test]
fn zero_dimension_is_corrupt() {
    let r = probe(&fixtures::png_with_header_dims(0, 10), &lim());
    assert!(matches!(r, Err(ForgeError::Corrupt(_))), "{r:?}");
    let r = probe(&fixtures::avif_with_ispe(0, 10), &lim());
    assert!(matches!(r, Err(ForgeError::Corrupt(_))), "{r:?}");
}

#[test]
fn avif_ispe_dimensions_parsed() {
    let p = probe(&fixtures::avif_with_ispe(1920, 1080), &lim()).unwrap();
    assert_eq!(
        p,
        Probe {
            format: Format::Avif,
            width: 1920,
            height: 1080,
            animated: false
        }
    );
    let r = probe(&fixtures::avif_with_ispe(100_000, 100_000), &lim());
    assert_eq!(
        r,
        Err(ForgeError::TooManyPixels {
            pixels: 10_000_000_000
        })
    );
}

#[test]
fn avif_without_ispe_is_corrupt() {
    let r = probe(&fixtures::avif_without_ispe(), &lim());
    assert!(matches!(r, Err(ForgeError::Corrupt(_))), "{r:?}");
}

#[test]
fn avif_malformed_boxes_do_not_panic_or_loop() {
    // box claiming size 0 / 1 / huge, nested meta boxes
    let mut b = fixtures::avif_with_ispe(8, 8);
    for cut in 0..b.len() {
        let _ = probe(&b[..cut], &lim());
    }
    b.extend_from_slice(&[0, 0, 0, 1, b'm', b'e', b't', b'a', 0xFF, 0xFF, 0xFF, 0xFF]);
    let _ = probe(&b, &lim());
    // deeply nested meta/iprp/ipco chain
    let mut nested = b"\0\0\0\x14ftypavif\0\0\0\0avif".to_vec();
    let mut inner: Vec<u8> = Vec::new();
    for _ in 0..200 {
        let mut payload = vec![0, 0, 0, 0];
        payload.extend_from_slice(&inner);
        let mut bx = ((payload.len() + 8) as u32).to_be_bytes().to_vec();
        bx.extend_from_slice(b"meta");
        bx.extend_from_slice(&payload);
        inner = bx;
    }
    nested.extend_from_slice(&inner);
    assert!(matches!(
        probe(&nested, &lim()),
        Err(ForgeError::Corrupt(_))
    ));
}

#[test]
fn svg_probe_size() {
    let svg = br#"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><rect width="10" height="10"/></svg>"#;
    let p = probe(svg, &lim()).unwrap();
    assert_eq!(
        p,
        Probe {
            format: Format::Svg,
            width: 120,
            height: 80,
            animated: false
        }
    );
    let vb = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 50 25"/>"#;
    let p = probe(vb, &lim()).unwrap();
    assert_eq!((p.width, p.height), (50, 25));
}

#[test]
fn svg_huge_size_is_refused() {
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="100000" height="100000"/>"#;
    assert_eq!(
        probe(svg, &lim()),
        Err(ForgeError::TooManyPixels {
            pixels: 10_000_000_000
        })
    );
}

#[test]
fn svg_with_external_reference_is_not_fetched() {
    let svg = br#"<?xml version="1.0"?>
<!DOCTYPE svg [<!ENTITY xxe SYSTEM "file:///etc/passwd"><!ENTITY x2 SYSTEM "http://127.0.0.1:9/x">]>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="10" height="10">
<image href="http://127.0.0.1:9/a.png" width="5" height="5"/>
<image xlink:href="file:///etc/passwd" width="5" height="5"/>
<text>&xxe;</text></svg>"#;
    let start = Instant::now();
    let _ = probe(svg, &lim());
    assert!(start.elapsed() < Duration::from_secs(2));
}

/// xorshift64* PRNG, deterministic.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
}

#[test]
fn random_bytes_never_panic() {
    let magics: Vec<Vec<u8>> = vec![
        b"\x89PNG\r\n\x1a\n".to_vec(),
        b"\xFF\xD8\xFF".to_vec(),
        b"GIF89a".to_vec(),
        b"RIFF\x10\0\0\0WEBPVP8X".to_vec(),
        b"\0\0\0\x1Cftypavif\0\0\0\0avif".to_vec(),
        b"BM".to_vec(),
        b"\0\0\x01\0\x02\0".to_vec(),
        b"II*\0".to_vec(),
        b"MM\0*".to_vec(),
        b"qoif".to_vec(),
        b"P6\n".to_vec(),
        b"<svg ".to_vec(),
        Vec::new(),
    ];
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for i in 0..2000 {
        for magic in &magics {
            let len = (rng.next() % 300) as usize;
            let mut buf = magic.clone();
            buf.extend((0..len).map(|_| rng.next() as u8));
            let _ = sniff(&buf);
            match probe(&buf, &lim()) {
                Ok(p) => assert!(p.width > 0 && p.height > 0, "iter {i}"),
                Err(e) => assert!(!e.code().is_empty()),
            }
        }
    }
}

#[test]
fn ico_bmp_style_uses_largest_entry_and_zero_means_256() {
    let p = probe(
        &fixtures::ico_bmp_style(&[(16, 16), (48, 48), (0, 0)]),
        &lim(),
    )
    .unwrap();
    assert_eq!(
        p,
        Probe {
            format: Format::Ico,
            width: 256,
            height: 256,
            animated: false
        }
    );
    let p = probe(&fixtures::ico_bmp_style(&[(32, 16), (16, 16)]), &lim()).unwrap();
    assert_eq!((p.width, p.height), (32, 16));
}

#[test]
fn ico_png_entry_uses_png_ihdr_dims() {
    let png = fixtures::png(40, 30, [1, 2, 3, 255]);
    let p = probe(&fixtures::ico_with_png(0, 0, &png), &lim()).unwrap();
    assert_eq!((p.format, p.width, p.height), (Format::Ico, 40, 30));
}

#[test]
fn ico_truncated_directory_is_corrupt() {
    let ico = fixtures::ico_bmp_style(&[(16, 16), (32, 32)]);
    for cut in [6usize, 10, 21, 30] {
        let r = probe(&ico[..cut], &lim());
        assert!(matches!(r, Err(ForgeError::Corrupt(_))), "cut {cut}: {r:?}");
    }
    // entry offset pointing outside the file
    let mut bad = ico.clone();
    bad[6 + 12..6 + 16].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(matches!(probe(&bad, &lim()), Err(ForgeError::Corrupt(_))));
}

#[test]
fn ico_png_pixel_bomb_is_refused() {
    let bomb = fixtures::png_with_header_dims(100_000, 100_000);
    let r = probe(&fixtures::ico_with_png(0, 0, &bomb), &lim());
    assert_eq!(
        r,
        Err(ForgeError::TooManyPixels {
            pixels: 10_000_000_000
        })
    );
}

#[test]
fn ico_bmp_inner_header_bigger_than_directory_is_caught() {
    let r = probe(&fixtures::ico_bmp_raw(&[(0, 0, 12_000, 24_000)]), &lim());
    assert_eq!(
        r,
        Err(ForgeError::TooManyPixels {
            pixels: 144_000_000
        })
    );
    let r = probe(&fixtures::ico_bmp_raw(&[(16, 16, 8000, 16_000)]), &lim());
    assert_eq!(r, Err(ForgeError::TooManyPixels { pixels: 64_000_000 }));
}

#[test]
fn ico_with_300_entries_is_corrupt() {
    assert_eq!(
        probe(&fixtures::ico_with_entries(300), &lim()),
        Err(ForgeError::Corrupt("ico has too many entries".into()))
    );
    assert!(probe(&fixtures::ico_with_entries(256), &lim()).is_ok());
}

#[test]
fn ico_hidden_big_entry_is_caught() {
    let r = probe(
        &fixtures::ico_bmp_raw(&[(16, 16, 16, 32), (16, 16, 8000, 16_000)]),
        &lim(),
    );
    assert_eq!(r, Err(ForgeError::TooManyPixels { pixels: 64_000_000 }));
}

#[test]
fn ico_valid_small_bmp_entries_still_ok() {
    let p = probe(&fixtures::ico_bmp_style(&[(16, 16), (32, 32)]), &lim()).unwrap();
    assert_eq!((p.format, p.width, p.height), (Format::Ico, 32, 32));
    let p = probe(&fixtures::ico_bmp_raw(&[(0, 0, 256, 512)]), &lim()).unwrap();
    assert_eq!((p.width, p.height), (256, 256));
}

#[test]
fn ico_bmp_header_truncated_is_corrupt() {
    let full = fixtures::bmp_info_header(16, 32);
    for cut in [0usize, 4, 11] {
        let r = probe(&fixtures::ico_with_raw_entry(16, 16, &full[..cut]), &lim());
        assert!(matches!(r, Err(ForgeError::Corrupt(_))), "cut {cut}: {r:?}");
    }
    for (bw, bh) in [
        (0, 32),
        (16, 0),
        (70_000, 32),
        (16, 200_000),
        (i32::MIN, 32),
    ] {
        let r = probe(&fixtures::ico_bmp_raw(&[(16, 16, bw, bh)]), &lim());
        assert!(matches!(r, Err(ForgeError::Corrupt(_))), "{bw}x{bh}: {r:?}");
    }
}
