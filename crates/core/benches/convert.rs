//! Native conversion benchmarks (`cargo bench -p image-forge-core`). Inputs are generated
//! here (deterministic noisy gradients), nothing is read from disk. The numbers are for
//! native code; the wasm build in a browser is slower by a constant factor. See
//! `docs/benchmarks.md` for the recorded results and the machine they were taken on.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::hint::black_box;
use std::time::Duration;

use criterion::{Criterion, criterion_group, criterion_main};
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};
use image_forge_core::{Format, Limits, Options, convert, probe};

/// Deterministic gradient with xorshift noise, RGB8.
fn noisy_rgb(w: u32, h: u32) -> Vec<u8> {
    let mut s = 0x9E37_79B9_7F4A_7C15u64;
    let mut raw = Vec::with_capacity(w as usize * h as usize * 3);
    for y in 0..h {
        for x in 0..w {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            let n = (s & 0x1F) as u32;
            raw.push(((x * 255 / w) + n).min(255) as u8);
            raw.push(((y * 255 / h) + n).min(255) as u8);
            raw.push((((x + y) * 255 / (w + h)) + n).min(255) as u8);
        }
    }
    raw
}

fn jpeg(w: u32, h: u32) -> Vec<u8> {
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, 85)
        .write_image(&noisy_rgb(w, h), w, h, ExtendedColorType::Rgb8)
        .unwrap();
    out
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(&noisy_rgb(w, h), w, h, ExtendedColorType::Rgb8)
        .unwrap();
    out
}

fn opts(target: Format) -> Options {
    Options {
        target,
        ..Options::default()
    }
}

fn bench(c: &mut Criterion) {
    let jpeg12 = jpeg(4000, 3000);
    let png4 = png(2000, 2000);
    let png12 = png(4000, 3000);
    let limits = Limits::default();

    let mut g = c.benchmark_group("convert");
    g.sample_size(10)
        .warm_up_time(Duration::from_millis(500))
        .measurement_time(Duration::from_secs(5));

    let o = opts(Format::WebP);
    g.bench_function("jpeg_12mp_to_webp", |b| {
        b.iter(|| convert(black_box(&jpeg12), &o, &limits).unwrap())
    });
    let o = Options {
        quality: 80,
        ..opts(Format::Jpeg)
    };
    g.bench_function("jpeg_12mp_to_jpeg_q80", |b| {
        b.iter(|| convert(black_box(&jpeg12), &o, &limits).unwrap())
    });
    let o = opts(Format::Png);
    g.bench_function("jpeg_12mp_to_png", |b| {
        b.iter(|| convert(black_box(&jpeg12), &o, &limits).unwrap())
    });
    let o = Options {
        max_width: Some(1600),
        ..opts(Format::Png)
    };
    g.bench_function("png_12mp_resize_to_1600_wide", |b| {
        b.iter(|| convert(black_box(&png12), &o, &limits).unwrap())
    });
    g.bench_function("probe_12mp_jpeg_header_only", |b| {
        b.iter(|| probe(black_box(&jpeg12), &limits).unwrap())
    });
    g.finish();

    // AVIF (rav1e) takes seconds per megapixel: fewer samples, longer window.
    let mut g = c.benchmark_group("convert_slow");
    g.sample_size(10)
        .warm_up_time(Duration::from_millis(500))
        .measurement_time(Duration::from_secs(10));
    let o = opts(Format::Avif);
    g.bench_function("png_4mp_to_avif", |b| {
        b.iter(|| convert(black_box(&png4), &o, &limits).unwrap())
    });
    g.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
