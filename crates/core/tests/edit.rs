//! Non-destructive edit recipe: the reference implementation of every operation (export path).
use image::{Rgba, Rgba32FImage};
use image_forge_core::edit::{Recipe, Rect, apply, apply_rgba8};

fn gradient(w: u32, h: u32) -> image::RgbaImage {
    image::RgbaImage::from_fn(w, h, |x, y| {
        Rgba([
            (x * 255 / w.max(1)) as u8,
            (y * 255 / h.max(1)) as u8,
            ((x + y) * 7 % 256) as u8,
            255,
        ])
    })
}

fn flat(w: u32, h: u32, v: f32) -> Rgba32FImage {
    Rgba32FImage::from_pixel(w, h, Rgba([v, v, v, 1.0]))
}

#[test]
fn identity_recipe_is_byte_identical_and_cheap() {
    let img = gradient(37, 23);
    let r = Recipe::default();
    assert!(r.is_identity());
    assert_eq!(apply_rgba8(img.clone(), &r), img);
}

#[test]
fn a_curve_through_the_corners_is_identity() {
    let r = Recipe {
        curve: vec![(0.0, 0.0), (1.0, 1.0)],
        ..Recipe::default()
    };
    assert!(r.is_identity());
    let img = gradient(16, 16);
    assert_eq!(apply_rgba8(img.clone(), &r), img);
    // the same through the maths, not only the shortcut
    let r = Recipe {
        curve: vec![(0.0, 0.0), (0.5, 0.5), (1.0, 1.0)],
        ..Recipe::default()
    };
    assert!(!r.is_identity(), "three points are not short-circuited");
    let out = apply_rgba8(img.clone(), &r);
    for (a, b) in img.pixels().zip(out.pixels()) {
        for c in 0..3 {
            assert!(a.0[c].abs_diff(b.0[c]) <= 1, "{:?} vs {:?}", a, b);
        }
    }
}

#[test]
fn exposure_plus_one_ev_doubles_linear_light_and_clamps() {
    let mut img = flat(2, 2, 0.25);
    apply(
        &mut img,
        &Recipe {
            exposure: 1.0,
            ..Recipe::default()
        },
    );
    assert!((img.get_pixel(0, 0).0[0] - 0.5).abs() < 1e-5);
    let mut img = flat(2, 2, 0.75);
    apply(
        &mut img,
        &Recipe {
            exposure: 1.0,
            ..Recipe::default()
        },
    );
    assert!(
        (img.get_pixel(0, 0).0[0] - 1.0).abs() < 1e-6,
        "clamped to 1"
    );
    assert_eq!(img.get_pixel(0, 0).0[3], 1.0, "alpha untouched");
}

#[test]
fn rotate_90_four_times_and_flips_twice_are_identity() {
    let img = gradient(5, 3);
    let once = apply_rgba8(
        img.clone(),
        &Recipe {
            rotate: 90,
            ..Recipe::default()
        },
    );
    assert_eq!(once.dimensions(), (3, 5));
    let mut cur = img.clone();
    for _ in 0..4 {
        cur = apply_rgba8(
            cur,
            &Recipe {
                rotate: 90,
                ..Recipe::default()
            },
        );
    }
    assert_eq!(cur, img);
    let flipped = apply_rgba8(
        apply_rgba8(
            img.clone(),
            &Recipe {
                flip_h: true,
                flip_v: true,
                ..Recipe::default()
            },
        ),
        &Recipe {
            flip_h: true,
            flip_v: true,
            ..Recipe::default()
        },
    );
    assert_eq!(flipped, img);
    let r180 = apply_rgba8(
        img.clone(),
        &Recipe {
            rotate: 180,
            ..Recipe::default()
        },
    );
    let flips = apply_rgba8(
        img,
        &Recipe {
            flip_h: true,
            flip_v: true,
            ..Recipe::default()
        },
    );
    assert_eq!(r180, flips);
}

#[test]
fn rotation_goes_clockwise() {
    // 2x1: left red, right blue; rotated 90 clockwise: red on top
    let mut img = image::RgbaImage::new(2, 1);
    img.put_pixel(0, 0, Rgba([255, 0, 0, 255]));
    img.put_pixel(1, 0, Rgba([0, 0, 255, 255]));
    let out = apply_rgba8(
        img,
        &Recipe {
            rotate: 90,
            ..Recipe::default()
        },
    );
    assert_eq!(out.dimensions(), (1, 2));
    assert_eq!(out.get_pixel(0, 0).0[0], 255);
    assert_eq!(out.get_pixel(0, 1).0[2], 255);
}

#[test]
fn crop_is_clamped_to_the_image_and_never_empty() {
    let img = gradient(10, 8);
    let exact = apply_rgba8(
        img.clone(),
        &Recipe {
            crop: Some(Rect {
                x: 2,
                y: 3,
                w: 4,
                h: 2,
            }),
            ..Recipe::default()
        },
    );
    assert_eq!(exact.dimensions(), (4, 2));
    assert_eq!(exact.get_pixel(0, 0), img.get_pixel(2, 3));
    // partly outside: shrunk to what is inside
    let out = apply_rgba8(
        img.clone(),
        &Recipe {
            crop: Some(Rect {
                x: 8,
                y: 6,
                w: 100,
                h: 100,
            }),
            ..Recipe::default()
        },
    );
    assert_eq!(out.dimensions(), (2, 2));
    // zero size and fully outside: at least 1x1 inside the image
    for rect in [
        Rect {
            x: 3,
            y: 3,
            w: 0,
            h: 0,
        },
        Rect {
            x: 500,
            y: 500,
            w: 5,
            h: 5,
        },
        Rect {
            x: u32::MAX,
            y: u32::MAX,
            w: u32::MAX,
            h: u32::MAX,
        },
    ] {
        let out = apply_rgba8(
            img.clone(),
            &Recipe {
                crop: Some(rect),
                ..Recipe::default()
            },
        );
        assert!(
            out.width() >= 1 && out.height() >= 1 && out.width() <= 10 && out.height() <= 8,
            "{rect:?}"
        );
    }
}

#[test]
fn crop_happens_before_rotation() {
    let img = gradient(10, 8);
    let out = apply_rgba8(
        img,
        &Recipe {
            crop: Some(Rect {
                x: 0,
                y: 0,
                w: 6,
                h: 2,
            }),
            rotate: 90,
            ..Recipe::default()
        },
    );
    assert_eq!(out.dimensions(), (2, 6));
}

#[test]
fn contrast_saturation_temperature_have_the_expected_direction() {
    let mut a = flat(1, 1, 0.5);
    apply(
        &mut a,
        &Recipe {
            contrast: 0.5,
            ..Recipe::default()
        },
    );
    assert!(
        a.get_pixel(0, 0).0[0] > 0.5,
        "contrast pushes light values up"
    );
    let mut d = flat(1, 1, 0.05);
    apply(
        &mut d,
        &Recipe {
            contrast: 0.5,
            ..Recipe::default()
        },
    );
    assert!(d.get_pixel(0, 0).0[0] < 0.05, "and dark values down");
    // mid grey (18 % linear) is the pivot
    let mut p = flat(1, 1, 0.18);
    apply(
        &mut p,
        &Recipe {
            contrast: 1.0,
            ..Recipe::default()
        },
    );
    assert!((p.get_pixel(0, 0).0[0] - 0.18).abs() < 1e-5);

    let mut s = Rgba32FImage::from_pixel(1, 1, Rgba([0.6, 0.3, 0.1, 1.0]));
    apply(
        &mut s,
        &Recipe {
            saturation: -1.0,
            ..Recipe::default()
        },
    );
    let g = s.get_pixel(0, 0).0;
    assert!(
        (g[0] - g[1]).abs() < 1e-5 && (g[1] - g[2]).abs() < 1e-5,
        "full desaturation is grey: {g:?}"
    );

    let mut w = flat(1, 1, 0.4);
    apply(
        &mut w,
        &Recipe {
            temperature: 1.0,
            ..Recipe::default()
        },
    );
    let p = w.get_pixel(0, 0).0;
    assert!(p[0] > 0.4 && p[2] < 0.4, "warm: more red, less blue: {p:?}");
}

#[test]
fn a_curve_remaps_tones_monotonically() {
    // lift the shadows: (0.25 -> 0.5)
    let r = Recipe {
        curve: vec![(0.0, 0.0), (0.25, 0.5), (1.0, 1.0)],
        ..Recipe::default()
    };
    let mut last = -1.0f32;
    for i in 0..=255u32 {
        let img = image::RgbaImage::from_pixel(1, 1, Rgba([i as u8, i as u8, i as u8, 255]));
        let v = apply_rgba8(img, &r).get_pixel(0, 0).0[0] as f32;
        assert!(v >= last, "monotone at {i}");
        last = v;
    }
    let img = image::RgbaImage::from_pixel(1, 1, Rgba([64, 64, 64, 255]));
    let v = apply_rgba8(img, &r).get_pixel(0, 0).0[0];
    assert!(v.abs_diff(128) <= 3, "64/255 ~ 0.25 maps to ~0.5, got {v}");
}

#[test]
fn degenerate_curves_are_ignored_not_fatal() {
    let img = gradient(4, 4);
    for curve in [
        vec![],
        vec![(0.5, 0.5)],
        vec![(0.2, 0.2), (0.2, 0.9)],
        vec![(f32::NAN, 0.0), (1.0, 1.0)],
    ] {
        let out = apply_rgba8(
            img.clone(),
            &Recipe {
                curve,
                ..Recipe::default()
            },
        );
        assert_eq!(out.dimensions(), (4, 4));
    }
}

#[test]
fn serde_round_trip_and_missing_fields_take_defaults() {
    let r: Recipe = serde_json::from_str(r#"{"v":1,"exposure":1.5,"rotate":270,"flipH":true,"crop":{"x":1,"y":2,"w":3,"h":4},"curve":[[0,0],[1,1]]}"#).unwrap();
    assert_eq!(r.exposure, 1.5);
    assert_eq!(r.rotate, 270);
    assert!(r.flip_h && !r.flip_v);
    assert_eq!(
        r.crop,
        Some(Rect {
            x: 1,
            y: 2,
            w: 3,
            h: 4
        })
    );
    assert_eq!(r.contrast, 0.0);
    let back: Recipe = serde_json::from_str(&serde_json::to_string(&r).unwrap()).unwrap();
    assert_eq!(back, r);
    // an older recipe with only a version
    let old: Recipe = serde_json::from_str(r#"{"v":1}"#).unwrap();
    assert!(old.is_identity());
}

#[test]
fn out_of_range_values_are_clamped() {
    let r = Recipe {
        exposure: 99.0,
        contrast: -9.0,
        saturation: 9.0,
        temperature: 9.0,
        rotate: 45,
        ..Recipe::default()
    }
    .sanitised();
    assert_eq!(
        (r.exposure, r.contrast, r.saturation, r.temperature),
        (3.0, -1.0, 1.0, 1.0)
    );
    assert_eq!(r.rotate, 0, "only quarter turns exist");
    let nan = Recipe {
        exposure: f32::NAN,
        ..Recipe::default()
    }
    .sanitised();
    assert_eq!(nan.exposure, 0.0);
}

#[test]
fn alpha_survives_every_operation() {
    let mut img = image::RgbaImage::from_pixel(3, 3, Rgba([200, 100, 50, 77]));
    img.put_pixel(1, 1, Rgba([10, 20, 30, 0]));
    let r = Recipe {
        exposure: 1.0,
        contrast: 0.3,
        saturation: 0.4,
        temperature: 0.2,
        curve: vec![(0.0, 0.1), (1.0, 0.9)],
        flip_h: true,
        ..Recipe::default()
    };
    let out = apply_rgba8(img, &r);
    assert!(
        out.pixels().filter(|p| p.0[3] == 77).count() == 8
            && out.pixels().filter(|p| p.0[3] == 0).count() == 1
    );
}

// ---- through the pipeline (Options.recipe) ----

use image_forge_core::{Format, Limits, Options, convert, prepare_rgba};

fn png_of(img: &image::RgbaImage) -> Vec<u8> {
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(
            img.as_raw(),
            img.width(),
            img.height(),
            image::ExtendedColorType::Rgba8,
        )
        .unwrap();
    out
}
use image::ImageEncoder as _;

#[test]
fn convert_applies_the_recipe_before_resizing() {
    let src = png_of(&gradient(40, 20));
    let opts = Options {
        target: Format::Png,
        max_width: Some(10),
        recipe: Some(Recipe {
            rotate: 90,
            ..Recipe::default()
        }),
        ..Options::default()
    };
    let out = convert(&src, &opts, &Limits::default()).unwrap();
    let dec = image::load_from_memory(&out).unwrap();
    // rotated to 20x40, then fitted into a 10 px wide box: 10x20
    assert_eq!((dec.width(), dec.height()), (10, 20));
}

#[test]
fn an_identity_recipe_changes_nothing_in_convert() {
    let src = png_of(&gradient(16, 16));
    let plain = convert(&src, &Options::default(), &Limits::default()).unwrap();
    let with = convert(
        &src,
        &Options {
            recipe: Some(Recipe::default()),
            ..Options::default()
        },
        &Limits::default(),
    )
    .unwrap();
    assert_eq!(plain, with);
}

#[test]
fn prepare_rgba_applies_the_recipe_too() {
    let opts = Options {
        recipe: Some(Recipe {
            crop: Some(Rect {
                x: 0,
                y: 0,
                w: 4,
                h: 2,
            }),
            ..Recipe::default()
        }),
        ..Options::default()
    };
    let img = prepare_rgba(vec![200; 8 * 8 * 4], 8, 8, &opts, &Limits::default()).unwrap();
    assert_eq!(img.dimensions(), (4, 2));
}

#[test]
fn a_crop_can_bring_a_big_image_under_the_avif_cap() {
    // header says 17 MP, the crop leaves 1 MP: the early AVIF size check must not judge the uncropped size
    let opts = Options {
        target: Format::Avif,
        recipe: Some(Recipe {
            crop: Some(Rect {
                x: 0,
                y: 0,
                w: 100,
                h: 100,
            }),
            ..Recipe::default()
        }),
        ..Options::default()
    };
    let big = png_of(&image::RgbaImage::new(4250, 4000));
    let r = convert(&big, &opts, &Limits::default());
    if cfg!(feature = "avif-encode") {
        assert!(r.is_ok(), "{r:?}");
    }
}

#[test]
fn svg_input_gets_the_recipe_too() {
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="#06c"/></svg>"##;
    let opts = Options {
        svg_width: Some(40),
        recipe: Some(Recipe {
            rotate: 90,
            ..Recipe::default()
        }),
        ..Options::default()
    };
    let out = convert(svg, &opts, &Limits::default()).unwrap();
    let dec = image::load_from_memory(&out).unwrap();
    assert_eq!((dec.width(), dec.height()), (20, 40));
}

#[test]
fn colour_only_recipes_keep_the_early_avif_size_refusal() {
    // a 17 MP header followed by nothing: refused from the header (encode_failed) before any decoding (corrupt)
    let mut big = png_of(&image::RgbaImage::new(4250, 4000));
    big.truncate(100);
    let avif = |recipe: Option<Recipe>| Options {
        target: Format::Avif,
        recipe,
        ..Options::default()
    };
    if !cfg!(feature = "avif-encode") {
        return;
    }
    let early = |r| {
        convert(&big, &avif(r), &Limits::default())
            .unwrap_err()
            .code()
    };
    assert_eq!(early(None), "encode_failed");
    assert_eq!(
        early(Some(Recipe {
            exposure: 0.1,
            ..Recipe::default()
        })),
        "encode_failed"
    );
    assert_eq!(
        early(Some(Recipe {
            rotate: 90,
            flip_h: true,
            ..Recipe::default()
        })),
        "encode_failed"
    );
    // a crop can shrink the image, so the verdict waits for the decode (and fails there on the truncated data)
    let crop = Recipe {
        crop: Some(Rect {
            x: 0,
            y: 0,
            w: 100,
            h: 100,
        }),
        ..Recipe::default()
    };
    assert_eq!(early(Some(crop)), "corrupt");
}

#[test]
fn contrast_at_minus_one_is_continuous_not_a_cliff_at_black() {
    let mut a = Rgba32FImage::from_pixel(1, 1, Rgba([0.0, 0.0, 0.0, 1.0]));
    let mut b = Rgba32FImage::from_pixel(1, 1, Rgba([0.0004, 0.0004, 0.0004, 1.0]));
    let r = Recipe {
        contrast: -1.0,
        ..Recipe::default()
    };
    apply(&mut a, &r);
    apply(&mut b, &r);
    assert!(
        (b.get_pixel(0, 0).0[0] - a.get_pixel(0, 0).0[0]).abs() < 0.02,
        "black and near-black stay close"
    );
}

#[test]
fn curve_lut_samples_the_same_curve_the_export_uses() {
    let none = Recipe::default().curve_lut(5);
    assert_eq!(none, vec![0.0, 0.25, 0.5, 0.75, 1.0]);
    let r = Recipe {
        curve: vec![(0.0, 0.0), (0.25, 0.5), (1.0, 1.0)],
        ..Recipe::default()
    };
    let lut = r.curve_lut(1025);
    assert_eq!(lut.len(), 1025);
    assert!(
        (lut[256] - 0.5).abs() < 1e-3,
        "x = 0.25 maps to 0.5: {}",
        lut[256]
    );
    assert!(lut.windows(2).all(|w| w[1] >= w[0]), "monotone");
    // an unusable curve is the identity ramp, like in apply
    assert_eq!(
        Recipe {
            curve: vec![(0.5, 0.5)],
            ..Recipe::default()
        }
        .curve_lut(3),
        vec![0.0, 0.5, 1.0]
    );
    assert_eq!(Recipe::default().curve_lut(0).len(), 2, "n is clamped");
}
