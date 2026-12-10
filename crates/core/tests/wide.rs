//! 16-bit PNG/TIFF sources stay 16-bit end to end for PNG/TIFF targets, and are dithered (never truncated)
//! when they must become 8-bit.
use image::{DynamicImage, ImageDecoder, ImageEncoder, Rgba, RgbaImage};
use image_forge_core::edit::Recipe;
use image_forge_core::wide::{MAX_WIDE_BYTES, Rgba16Image, dither_to_rgba8, planned_bytes};
use image_forge_core::{Format, Limits, Options, convert};

/// Horizontal ramp over a narrow 16-bit range: only ~31 distinct 8-bit levels across 1024 pixels.
fn ramp(w: u32, h: u32, lo: u16, hi: u16) -> Rgba16Image {
    Rgba16Image::from_fn(w, h, |x, _| {
        let v = lo + ((u32::from(hi - lo) * x) / (w - 1)) as u16;
        Rgba([v, v, v, 65535])
    })
}

fn png16(img: &Rgba16Image) -> Vec<u8> {
    let mut out = Vec::new();
    DynamicImage::ImageRgba16(img.clone())
        .write_with_encoder(image::codecs::png::PngEncoder::new(&mut out))
        .unwrap();
    out
}

fn tiff16(img: &Rgba16Image) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    DynamicImage::ImageRgba16(img.clone())
        .write_with_encoder(image::codecs::tiff::TiffEncoder::new(&mut out))
        .unwrap();
    out.into_inner()
}

fn opts(target: Format) -> Options {
    Options {
        target,
        ..Options::default()
    }
}

fn color_of_png(bytes: &[u8]) -> image::ColorType {
    image::codecs::png::PngDecoder::new(std::io::Cursor::new(bytes))
        .unwrap()
        .color_type()
}

#[test]
fn png_to_png_keeps_sixteen_bits_exactly() {
    let src = ramp(300, 4, 1000, 9000);
    let out = convert(&png16(&src), &opts(Format::Png), &Limits::default()).unwrap();
    assert_eq!(color_of_png(&out), image::ColorType::Rgba16);
    let back = image::load_from_memory(&out).unwrap().into_rgba16();
    assert_eq!(back, src, "identity conversion changes no sample");
}

#[test]
fn tiff_to_tiff_and_tiff_to_png_keep_sixteen_bits() {
    let src = ramp(64, 3, 500, 60000);
    let tiff = convert(&tiff16(&src), &opts(Format::Tiff), &Limits::default()).unwrap();
    assert_eq!(image::load_from_memory(&tiff).unwrap().into_rgba16(), src);
    let png = convert(&tiff16(&src), &opts(Format::Png), &Limits::default()).unwrap();
    assert_eq!(color_of_png(&png), image::ColorType::Rgba16);
    assert_eq!(image::load_from_memory(&png).unwrap().into_rgba16(), src);
}

#[test]
fn eight_bit_targets_are_dithered_not_banded() {
    let src = ramp(1024, 8, 0, 8000); // 8000/257 = 31 levels over 1024 px: plain truncation gives steps of 1 every 33 px
    let bmp = convert(&png16(&src), &opts(Format::Bmp), &Limits::default()).unwrap();
    let out = image::load_from_memory(&bmp).unwrap().into_rgba8();
    // ordered dithering mixes neighbouring levels: both levels appear within each 4-pixel cell around a transition
    let mut max_step = 0u8;
    let mut distinct_runs = 0;
    for y in 0..8 {
        let mut last = out.get_pixel(0, y).0[0];
        for x in 1..1024 {
            let v = out.get_pixel(x, y).0[0];
            max_step = max_step.max(v.abs_diff(last));
            if v != last {
                distinct_runs += 1;
            }
            last = v;
        }
    }
    assert!(max_step <= 2, "no banding cliffs: {max_step}");
    // truncation would change level ~31 times per row; dithering flips back and forth far more often
    assert!(
        distinct_runs > 8 * 60,
        "dither toggles between levels: {distinct_runs}"
    );
    // and keeps the average tone: mean of a row ~ true mean / 257
    let mean: f64 = (0..1024)
        .map(|x| f64::from(out.get_pixel(x, 0).0[0]))
        .sum::<f64>()
        / 1024.0;
    let truth: f64 = (0..1024)
        .map(|x| f64::from(src.get_pixel(x, 0).0[0]) / 257.0)
        .sum::<f64>()
        / 1024.0;
    assert!((mean - truth).abs() < 0.6, "{mean} vs {truth}");
}

#[test]
fn dither_helper_is_deterministic_and_exact_at_the_ends() {
    let img = Rgba16Image::from_fn(8, 8, |x, _| {
        if x < 4 {
            Rgba([0, 0, 0, 0])
        } else {
            Rgba([65535, 65535, 65535, 65535])
        }
    });
    let a = dither_to_rgba8(&img);
    assert_eq!(a, dither_to_rgba8(&img));
    assert_eq!(a.get_pixel(0, 0).0, [0, 0, 0, 0]);
    assert_eq!(a.get_pixel(7, 7).0, [255, 255, 255, 255]);
}

#[test]
fn a_recipe_is_applied_in_sixteen_bits_and_alpha_survives() {
    let src = Rgba16Image::from_fn(16, 16, |x, _| Rgba([x as u16 * 1000, 20000, 30000, 40000]));
    let o = Options {
        target: Format::Png,
        recipe: Some(Recipe {
            exposure: 1.0,
            flip_h: true,
            ..Recipe::default()
        }),
        ..Options::default()
    };
    let out = convert(&png16(&src), &o, &Limits::default()).unwrap();
    assert_eq!(color_of_png(&out), image::ColorType::Rgba16);
    let back = image::load_from_memory(&out).unwrap().into_rgba16();
    assert!(back.pixels().all(|p| p.0[3] == 40000), "alpha untouched");
    assert!(back.get_pixel(0, 0).0[1] > 20000, "brighter");
    // finer than 8 bits: two inputs one 16-bit step apart stay different after a small edit
    let near = Rgba16Image::from_fn(2, 1, |x, _| Rgba([30000 + x as u16, 30000, 30000, 65535]));
    let o = Options {
        target: Format::Png,
        recipe: Some(Recipe {
            exposure: 0.05,
            ..Recipe::default()
        }),
        ..Options::default()
    };
    let b = image::load_from_memory(&convert(&png16(&near), &o, &Limits::default()).unwrap())
        .unwrap()
        .into_rgba16();
    assert_ne!(b.get_pixel(0, 0), b.get_pixel(1, 0));
}

#[test]
fn resize_happens_in_sixteen_bits() {
    let src = ramp(200, 100, 100, 50000);
    let o = Options {
        target: Format::Png,
        max_width: Some(50),
        ..Options::default()
    };
    let out = convert(&png16(&src), &o, &Limits::default()).unwrap();
    assert_eq!(color_of_png(&out), image::ColorType::Rgba16);
    let d = image::load_from_memory(&out).unwrap();
    assert_eq!((d.width(), d.height()), (50, 25));
}

#[test]
fn eight_bit_sources_are_untouched_by_the_wide_path() {
    let src = RgbaImage::from_fn(8, 8, |x, y| Rgba([x as u8 * 30, y as u8 * 30, 7, 255]));
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(src.as_raw(), 8, 8, image::ExtendedColorType::Rgba8)
        .unwrap();
    let out = convert(&png, &opts(Format::Png), &Limits::default()).unwrap();
    assert_eq!(color_of_png(&out), image::ColorType::Rgba8);
}

#[test]
fn the_wide_buffers_are_planned_and_bounded() {
    // decode peak, working copy and encoder output: 24 bytes per pixel
    assert_eq!(planned_bytes(1000, 1000), 24_000_000);
    assert!(
        planned_bytes(50_000_000, 1) <= MAX_WIDE_BYTES,
        "a 50 MP image fits the budget (well under the 2 GiB wasm cap)"
    );
    const { assert!(MAX_WIDE_BYTES < 2 * 1024 * 1024 * 1024) };
}

#[test]
fn sixteen_bit_resize_premultiplies_alpha_so_transparent_pixels_do_not_bleed() {
    // left half opaque white, right half fully transparent but with a loud colour: a straight-alpha resize would tint the edge
    let src = Rgba16Image::from_fn(8, 2, |x, _| {
        if x < 4 {
            Rgba([65535, 65535, 65535, 65535])
        } else {
            Rgba([65535, 0, 0, 0])
        }
    });
    let o = Options {
        target: Format::Png,
        max_width: Some(4),
        ..Options::default()
    };
    let out = image::load_from_memory(&convert(&png16(&src), &o, &Limits::default()).unwrap())
        .unwrap()
        .into_rgba16();
    for p in out.pixels().filter(|p| p.0[3] > 1000) {
        assert!(
            p.0[1] > 60000 && p.0[2] > 60000,
            "visible pixels stay white, not pink: {:?}",
            p.0
        );
    }
}

#[test]
fn sixteen_bit_resize_matches_the_eight_bit_resizer_on_the_same_picture() {
    // same smooth picture at 8 and 16 bits (16 = 8 * 257): the resized results agree to one 8-bit level
    let img8 = RgbaImage::from_fn(64, 48, |x, y| {
        Rgba([(x * 4) as u8, (y * 5) as u8, ((x + y) * 2) as u8, 255])
    });
    let img16 = Rgba16Image::from_fn(64, 48, |x, y| {
        let p = img8.get_pixel(x, y).0;
        Rgba([
            u16::from(p[0]) * 257,
            u16::from(p[1]) * 257,
            u16::from(p[2]) * 257,
            65535,
        ])
    });
    let mut png8 = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png8)
        .write_image(img8.as_raw(), 64, 48, image::ExtendedColorType::Rgba8)
        .unwrap();
    let o = Options {
        target: Format::Bmp,
        max_width: Some(20),
        ..Options::default()
    };
    let a = image::load_from_memory(&convert(&png8, &o, &Limits::default()).unwrap())
        .unwrap()
        .into_rgba8();
    let b = image::load_from_memory(&convert(&png16(&img16), &o, &Limits::default()).unwrap())
        .unwrap()
        .into_rgba8();
    assert_eq!(a.dimensions(), b.dimensions());
    for (p, q) in a.pixels().zip(b.pixels()) {
        for c in 0..3 {
            assert!(p.0[c].abs_diff(q.0[c]) <= 2, "{:?} vs {:?}", p, q);
        }
    }
}
