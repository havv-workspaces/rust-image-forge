//! Every readable source format converted to every writable target format.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use image::RgbaImage;
use image_forge_core::{Format, Limits, Options, convert, encode, probe};

const W: u32 = 16;
const H: u32 = 8;

fn base() -> RgbaImage {
    RgbaImage::from_fn(W, H, |x, y| {
        image::Rgba([(x * 16) as u8, (y * 32) as u8, ((x + y) * 8) as u8, 255])
    })
}

fn opts(target: Format) -> Options {
    Options {
        target,
        svg_width: Some(W),
        ..Options::default()
    }
}

/// A 16x8 opaque source in `src`. SVG is a literal string; others are encoded by core.
fn source(src: Format) -> Vec<u8> {
    if src == Format::Svg {
        return br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="8"><rect width="16" height="8" fill="#336699"/></svg>"##.to_vec();
    }
    encode(&base(), &opts(src)).unwrap()
}

fn has_avif_brand(b: &[u8]) -> bool {
    b.len() >= 12 && &b[4..8] == b"ftyp" && matches!(&b[8..12], b"avif" | b"avis" | b"mif1")
}

fn lossless_decode(dst: Format, bytes: &[u8]) -> Option<RgbaImage> {
    let f = match dst {
        Format::Png => image::ImageFormat::Png,
        Format::Bmp => image::ImageFormat::Bmp,
        Format::Tiff => image::ImageFormat::Tiff,
        Format::Tga => image::ImageFormat::Tga,
        Format::Qoi => image::ImageFormat::Qoi,
        Format::Pnm => image::ImageFormat::Pnm,
        _ => return None,
    };
    Some(
        image::load_from_memory_with_format(bytes, f)
            .unwrap()
            .to_rgba8(),
    )
}

#[test]
fn every_supported_pair_round_trips() {
    let lim = Limits::default();
    let mut failures = Vec::new();
    let mut ran = 0;
    for src in Format::ALL.into_iter().filter(|f| f.core_reads()) {
        let input = source(src);
        for dst in Format::ALL.into_iter().filter(|f| f.core_writes()) {
            ran += 1;
            let out = match convert(&input, &opts(dst), &lim) {
                Ok(o) => o,
                Err(e) => {
                    failures.push(format!(
                        "{} -> {}: convert failed: {e}",
                        src.name(),
                        dst.name()
                    ));
                    continue;
                }
            };
            if dst == Format::Avif && !has_avif_brand(&out) {
                failures.push(format!("{} -> avif: missing ftyp avif brand", src.name()));
            }
            match probe(&out, &lim) {
                Ok(p) if p.format == dst && (p.width, p.height) == (W, H) => {}
                Ok(p) => failures.push(format!(
                    "{} -> {}: probed {:?} {}x{}",
                    src.name(),
                    dst.name(),
                    p.format,
                    p.width,
                    p.height
                )),
                Err(e) => failures.push(format!(
                    "{} -> {}: probe failed: {e}",
                    src.name(),
                    dst.name()
                )),
            }
            // Pixel fidelity for lossless targets from a lossless source.
            if src == Format::Png
                && let Some(img) = lossless_decode(dst, &out)
                && img != base()
            {
                failures.push(format!("png -> {}: pixels differ", dst.name()));
            }
        }
    }
    assert!(ran >= 11 * 11 - 1, "matrix too small: {ran}");
    for f in &failures {
        eprintln!("FAIL {f}");
    }
    assert!(failures.is_empty(), "{} failing pairs", failures.len());
}
