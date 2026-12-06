#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "fixtures.rs"]
mod fixtures;

use std::time::{Duration, Instant};

use image_forge_core::{
    ForgeError, Format, Limits, Options, Probe, convert, encode, prepare, prepare_rgba, probe,
};

fn lim() -> Limits {
    Limits::default()
}

fn to(target: Format) -> Options {
    Options {
        target,
        ..Options::default()
    }
}

fn dims(bytes: &[u8]) -> (Format, u32, u32) {
    let p: Probe = probe(bytes, &lim()).unwrap();
    (p.format, p.width, p.height)
}

fn decode_rgba(bytes: &[u8]) -> image::RgbaImage {
    image::load_from_memory(bytes).unwrap().to_rgba8()
}

// ---- brief tests ----

#[test]
fn png_to_jpeg_to_png_keeps_size() {
    let src = fixtures::png(40, 30, [10, 200, 30, 255]);
    let jpg = convert(&src, &to(Format::Jpeg), &lim()).unwrap();
    assert_eq!(dims(&jpg), (Format::Jpeg, 40, 30));
    let png = convert(&jpg, &to(Format::Png), &lim()).unwrap();
    assert_eq!(dims(&png), (Format::Png, 40, 30));
}

#[test]
fn alpha_flattens_onto_white_for_jpeg() {
    let src = fixtures::transparent_png(4, 4);
    let jpg = convert(&src, &to(Format::Jpeg), &lim()).unwrap();
    for p in decode_rgba(&jpg).pixels() {
        for c in &p.0[..3] {
            assert!(*c >= 252, "{p:?}");
        }
    }
}

#[test]
fn orientation_is_applied_before_strip() {
    let src = fixtures::jpeg_with_orientation(40, 20, 6);
    let png = convert(&src, &to(Format::Png), &lim()).unwrap();
    assert_eq!(dims(&png), (Format::Png, 20, 40));
}

#[test]
fn metadata_is_stripped() {
    let src = fixtures::jpeg_with_orientation(40, 20, 6);
    for target in [Format::Png, Format::Jpeg, Format::WebP, Format::Tiff] {
        let out = convert(&src, &to(target), &lim()).unwrap();
        for needle in [&b"Exif"[..], b"GPS", b"http://ns.adobe.com/xap"] {
            assert!(
                !out.windows(needle.len()).any(|w| w == needle),
                "{target:?} output contains {needle:?}"
            );
        }
    }
}

#[test]
fn resize_fits_box_without_upscale() {
    let opts = Options {
        max_width: Some(100),
        ..Options::default()
    };
    let big = prepare(&fixtures::png(400, 200, [1, 2, 3, 255]), &opts, &lim()).unwrap();
    assert_eq!(big.dimensions(), (100, 50));
    let small = prepare(&fixtures::png(40, 20, [1, 2, 3, 255]), &opts, &lim()).unwrap();
    assert_eq!(small.dimensions(), (40, 20));
    let boxed = Options {
        max_width: Some(100),
        max_height: Some(10),
        ..Options::default()
    };
    let b = prepare(&fixtures::png(400, 200, [1, 2, 3, 255]), &boxed, &lim()).unwrap();
    assert_eq!(b.dimensions(), (20, 10));
}

#[test]
fn quality_changes_jpeg_size() {
    let src = fixtures::png_of(&fixtures::gradient(64, 64));
    let at = |q| {
        convert(
            &src,
            &Options {
                target: Format::Jpeg,
                quality: q,
                ..Options::default()
            },
            &lim(),
        )
        .unwrap()
        .len()
    };
    assert!(at(30) < at(95), "{} vs {}", at(30), at(95));
}

#[test]
fn truncated_jpeg_is_corrupt_not_panic() {
    let full = fixtures::jpeg(64, 48, 90);
    let half = &full[..full.len() / 2];
    let e = convert(half, &to(Format::Png), &lim()).unwrap_err();
    assert_eq!(e.code(), "corrupt", "{e:?}");
}

/// Deviation from the brief's literal values: pure P3 red (255,0,0) maps to sRGB
/// (1.22, -0.04, -0.02) in linear light, which any clipping CMM outputs as (255,0,0), so
/// "green > 0" cannot hold. An in-gamut P3 colour shows the conversion instead.
#[test]
fn icc_p3_is_converted() {
    let profile = fixtures::icc_profile(fixtures::P3_D50, 2.2);
    let src = fixtures::png_with_iccp(1, 1, [200, 100, 50], &profile);
    let out = prepare(&src, &Options::default(), &lim()).unwrap();
    let p = out.get_pixel(0, 0).0;
    assert!(p[0] >= 210 && p[2] <= 40 && p[3] == 255, "{p:?}");
    // Control: without the profile the pixel is untouched.
    let plain = fixtures::png(1, 1, [200, 100, 50, 255]);
    let out = prepare(&plain, &Options::default(), &lim()).unwrap();
    assert_eq!(out.get_pixel(0, 0).0, [200, 100, 50, 255]);
}

// ---- options ----

#[test]
fn options_deserialise_from_camel_case_json() {
    let o: Options = serde_json::from_str(
        r#"{"target":"webp","quality":55,"maxWidth":10,"maxHeight":20,"background":[1,2,3],"svgWidth":64}"#,
    )
    .unwrap();
    assert_eq!(o.target, Format::WebP);
    assert_eq!(o.quality, 55);
    assert_eq!((o.max_width, o.max_height), (Some(10), Some(20)));
    assert_eq!(o.background, [1, 2, 3]);
    assert_eq!(o.svg_width, Some(64));
    let d: Options = serde_json::from_str(r#"{"target":"JPG"}"#).unwrap();
    assert_eq!(d.target, Format::Jpeg);
    assert_eq!(d.quality, 80);
    assert_eq!(d.background, [255, 255, 255]);
    assert_eq!(Options::default().target, Format::Png);
    let e = serde_json::from_str::<Options>(r#"{"target":"MySecretFormat"}"#).unwrap_err();
    assert!(!e.to_string().contains("MySecretFormat"), "{e}");
}

// ---- formats ----

#[test]
fn gif_png_webp_bmp_tiff_qoi_tga_pnm_encode_decode_roundtrip_small() {
    let src = fixtures::png_of(&fixtures::gradient(16, 8));
    for target in [
        Format::Gif,
        Format::Png,
        Format::WebP,
        Format::Bmp,
        Format::Tiff,
        Format::Qoi,
        Format::Tga,
        Format::Pnm,
        Format::Jpeg,
        Format::Ico,
    ] {
        let out = convert(&src, &to(target), &lim()).unwrap_or_else(|e| panic!("{target:?}: {e}"));
        assert_eq!(dims(&out), (target, 16, 8), "{target:?}");
        // and back through the pipeline
        let back = prepare(&out, &Options::default(), &lim()).unwrap();
        assert_eq!(back.dimensions(), (16, 8), "{target:?}");
    }
}

#[test]
fn avif_output_has_avif_brand() {
    let src = fixtures::png_of(&fixtures::gradient(16, 8));
    let out = convert(&src, &to(Format::Avif), &lim()).unwrap();
    assert_eq!(&out[4..12], b"ftypavif");
}

#[test]
fn alpha_is_kept_for_png_webp_and_flattened_for_pnm() {
    let src = fixtures::transparent_png(4, 4);
    for target in [Format::Png, Format::WebP, Format::Tiff, Format::Qoi] {
        let out = convert(&src, &to(target), &lim()).unwrap();
        assert_eq!(
            prepare(&out, &Options::default(), &lim())
                .unwrap()
                .get_pixel(0, 0)[3],
            0
        );
    }
    let opts = Options {
        target: Format::Pnm,
        background: [0, 0, 255],
        ..Options::default()
    };
    let out = convert(&src, &opts, &lim()).unwrap();
    let back = prepare(&out, &Options::default(), &lim()).unwrap();
    assert_eq!(back.get_pixel(0, 0).0, [0, 0, 255, 255]);
}

#[test]
fn svg_is_not_writable_and_avif_not_readable() {
    let src = fixtures::png(2, 2, [0, 0, 0, 255]);
    assert_eq!(
        convert(&src, &to(Format::Svg), &lim()),
        Err(ForgeError::Unsupported {
            format: Format::Svg,
            write: true
        })
    );
    assert_eq!(
        prepare(&fixtures::avif_with_ispe(4, 4), &Options::default(), &lim()),
        Err(ForgeError::Unsupported {
            format: Format::Avif,
            write: false
        })
    );
}

#[test]
fn prepare_rgba_checks_limits_and_resizes() {
    let opts = Options {
        max_width: Some(2),
        ..Options::default()
    };
    let img = prepare_rgba(vec![7; 4 * 4 * 4], 4, 4, &opts, &lim()).unwrap();
    assert_eq!(img.dimensions(), (2, 2));
    let small = Limits {
        max_pixels: 10,
        ..Limits::default()
    };
    assert_eq!(
        prepare_rgba(vec![0; 4 * 4 * 4], 4, 4, &opts, &small),
        Err(ForgeError::TooManyPixels { pixels: 16 })
    );
    assert_eq!(
        prepare_rgba(vec![0; 5], 4, 4, &opts, &lim())
            .unwrap_err()
            .code(),
        "corrupt"
    );
    let ok = encode(&img, &to(Format::Png)).unwrap();
    assert_eq!(dims(&ok), (Format::Png, 2, 2));
}

#[test]
fn animated_gif_returns_first_frame() {
    let src = fixtures::gif(6, 4, 3);
    assert!(probe(&src, &lim()).unwrap().animated);
    let img = prepare(&src, &Options::default(), &lim()).unwrap();
    assert_eq!(img.dimensions(), (6, 4));
    assert_eq!(img.get_pixel(0, 0).0, [0, 10, 200, 255]);
}

#[test]
fn ico_bmp_entry_decodes_with_and_mask() {
    let src = fixtures::ico_bmp32(4, 2, [30, 20, 10, 255]);
    let img = prepare(&src, &Options::default(), &lim()).unwrap();
    assert_eq!(img.dimensions(), (4, 2));
    assert_eq!(img.get_pixel(0, 0).0[3], 0, "AND mask bit clears alpha");
    assert_eq!(img.get_pixel(1, 0).0, [10, 20, 30, 255]);
    assert_eq!(img.get_pixel(3, 1).0, [10, 20, 30, 255]);
}

#[test]
fn ico_bmp_1bpp_palette_entry_decodes() {
    // 3x2, 1 bpp, palette [black, red]; top row = 1,0,1; bottom row = 0,1,0
    let mut data = fixtures::bmp_info_header(3, 4);
    data[14] = 1; // bpp
    data.extend_from_slice(&[0, 0, 0, 0, 0, 0, 255, 0]); // BGRx palette
    data.extend_from_slice(&[0b0100_0000, 0, 0, 0]); // stored bottom row first
    data.extend_from_slice(&[0b1010_0000, 0, 0, 0]);
    data.extend_from_slice(&[0, 0, 0, 0, 0b0010_0000, 0, 0, 0]); // AND mask: top-right clear
    let img = prepare(
        &fixtures::ico_with_raw_entry(3, 2, &data),
        &Options::default(),
        &lim(),
    )
    .unwrap();
    assert_eq!(img.get_pixel(0, 0).0, [255, 0, 0, 255]);
    assert_eq!(img.get_pixel(1, 0).0, [0, 0, 0, 255]);
    assert_eq!(img.get_pixel(2, 0).0[3], 0);
    assert_eq!(img.get_pixel(1, 1).0, [255, 0, 0, 255]);
}

#[test]
fn ico_png_entry_decodes() {
    let png = fixtures::png(5, 3, [1, 2, 3, 255]);
    let img = prepare(
        &fixtures::ico_with_png(5, 3, &png),
        &Options::default(),
        &lim(),
    )
    .unwrap();
    assert_eq!(img.dimensions(), (5, 3));
    assert_eq!(img.get_pixel(4, 2).0, [1, 2, 3, 255]);
}

#[test]
fn ico_target_is_capped_to_256() {
    let src = fixtures::png(600, 300, [1, 2, 3, 255]);
    let out = convert(&src, &to(Format::Ico), &lim()).unwrap();
    assert_eq!(dims(&out), (Format::Ico, 256, 128));
}

#[test]
fn ico_truncated_or_odd_bmp_entries_are_errors() {
    // header says 64x64 but no pixel data follows
    let e = prepare(
        &fixtures::ico_bmp_raw(&[(64, 64, 64, 128)]),
        &Options::default(),
        &lim(),
    )
    .unwrap_err();
    assert_eq!(e.code(), "corrupt", "{e:?}");
    for cut in [6, 22, 30, 60] {
        let ico = fixtures::ico_bmp32(4, 2, [1, 2, 3, 255]);
        let r = prepare(&ico[..ico.len() - cut], &Options::default(), &lim());
        assert!(r.is_err() || cut < 8, "cut {cut}: {r:?}");
    }
}

// ---- errors ----

#[test]
fn error_messages_never_echo_input() {
    let marker = "MySecretProjectName";
    let mut jpeg_com = vec![0xFF, 0xD8, 0xFF, 0xFE, 0x00, (marker.len() + 2) as u8];
    jpeg_com.extend_from_slice(marker.as_bytes());
    jpeg_com.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11]);
    let inputs: Vec<Vec<u8>> = vec![
        format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"5\" height=\"5\"><g><{marker}></g></svg>").into_bytes(),
        format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"5\" height=\"5\"><rect fill=\"&{marker};\"/></svg>").into_bytes(),
        format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"5\" height=\"5\"><g id=\"{marker}\"><use href=\"#{marker}\"/></g></svg>").into_bytes(),
        fixtures::png_with_text_and_bad_idat(marker),
        jpeg_com,
        format!("P7\nWIDTH 2\nHEIGHT 2\nDEPTH 4\nMAXVAL 255\nTUPLTYPE {marker}\nENDHDR\n").into_bytes(),
        format!("P6\n20 20\n255\n{marker}").into_bytes(),
        [&b"II*\0\x08\0\0\0"[..], marker.as_bytes()].concat(),
        [&b"GIF89a\x02\0\x02\0\0\0\0"[..], marker.as_bytes()].concat(),
        [&b"RIFF\x20\0\0\0WEBPVP8 "[..], marker.as_bytes()].concat(),
    ];
    for input in inputs {
        let e = convert(&input, &to(Format::Png), &lim()).unwrap_err();
        let text = format!("{e} {e:?}");
        assert!(!text.contains(marker), "{marker} leaked in {text}");
        assert!(!text.to_lowercase().contains("secret"), "{text}");
    }
}

#[test]
fn corrupt_and_encode_carry_static_messages() {
    let e = convert(b"\x89PNG\r\n\x1a\nxx", &to(Format::Png), &lim()).unwrap_err();
    let msg: &'static str = match e {
        ForgeError::Corrupt(m) => m,
        other => panic!("{other:?}"),
    };
    assert!(!msg.is_empty());
    let encode_msg: fn(&ForgeError) -> Option<&'static str> = |e| match e {
        ForgeError::Encode(m) => Some(*m),
        _ => None,
    };
    assert_eq!(encode_msg(&ForgeError::Encode("x")), Some("x"));
}

#[test]
fn random_bytes_never_panic_in_convert() {
    let mut seed = 0x1234_5678u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let prefixes: [&[u8]; 10] = [
        b"\x89PNG\r\n\x1a\n",
        b"\xFF\xD8\xFF",
        b"GIF89a",
        b"RIFF\0\0\0\0WEBP",
        b"BM",
        b"\0\0\x01\0\x01\0",
        b"II*\0",
        b"qoif",
        b"P6 ",
        b"<svg ",
    ];
    for i in 0..600 {
        let mut buf = prefixes[i % prefixes.len()].to_vec();
        let n = (next() % 200) as usize;
        buf.extend((0..n).map(|_| next() as u8));
        let _ = convert(&buf, &to(Format::Png), &lim());
    }
    // valid images with random tails / bit flips
    let base = fixtures::png_of(&fixtures::gradient(8, 8));
    for i in 0..300 {
        let mut b = base.clone();
        let at = (next() as usize) % b.len();
        b[at] ^= 1 << (i % 8);
        let _ = convert(&b, &to(Format::Jpeg), &lim());
    }
}

// ---- SVG ----

fn svg_doc(attrs: &str, body: &str) -> Vec<u8> {
    format!("<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" {attrs}>{body}</svg>").into_bytes()
}

fn on_small_stack(input: Vec<u8>) -> (Result<image::RgbaImage, ForgeError>, Duration) {
    on_small_stack_with(input, Options::default())
}

fn on_small_stack_with(
    input: Vec<u8>,
    opts: Options,
) -> (Result<image::RgbaImage, ForgeError>, Duration) {
    std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(move || {
            let start = Instant::now();
            let r = prepare(&input, &opts, &Limits::default());
            (r, start.elapsed())
        })
        .unwrap()
        .join()
        .unwrap()
}

#[test]
fn svg_renders_at_requested_width() {
    let src = svg_doc(
        "width=\"20\" height=\"10\"",
        "<rect width=\"20\" height=\"10\" fill=\"#ff0000\"/>",
    );
    let img = prepare(&src, &Options::default(), &lim()).unwrap();
    assert_eq!(img.dimensions(), (1024, 512));
    assert_eq!(img.get_pixel(500, 200).0, [255, 0, 0, 255]);
    let opts = Options {
        svg_width: Some(40),
        ..Options::default()
    };
    let img = prepare(&src, &opts, &lim()).unwrap();
    assert_eq!(img.dimensions(), (40, 20));
    let clamped = Options {
        svg_width: Some(0),
        ..Options::default()
    };
    assert_eq!(
        prepare(&src, &clamped, &lim()).unwrap().dimensions(),
        (1, 1)
    );
}

#[test]
fn svg_transparent_background_and_text_without_fonts() {
    let src = svg_doc(
        "width=\"10\" height=\"10\"",
        "<text x=\"1\" y=\"8\">hello</text><rect x=\"5\" width=\"5\" height=\"10\" fill=\"blue\" fill-opacity=\"0.5\"/>",
    );
    let opts = Options {
        svg_width: Some(10),
        ..Options::default()
    };
    let img = prepare(&src, &opts, &lim()).unwrap();
    assert_eq!(img.get_pixel(1, 1).0[3], 0);
    let p = img.get_pixel(7, 5).0;
    assert!(
        p[2] >= 250 && (126..=129).contains(&p[3]),
        "unpremultiplied: {p:?}"
    );
}

#[test]
fn svg_external_and_data_images_are_not_loaded() {
    let inner =
        "PHN2ZyB4bWxucz0naHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmcnIHdpZHRoPScxJyBoZWlnaHQ9JzEnLz4=";
    let src = svg_doc(
        "width=\"10\" height=\"10\"",
        &format!(
            "<image href=\"file:///C:/Windows/win.ini\" width=\"10\" height=\"10\"/><image xlink:href=\"data:image/svg+xml;base64,{inner}\" width=\"10\" height=\"10\"/><image href=\"https://example.com/x.png\" width=\"10\" height=\"10\"/>"
        ),
    );
    let img = prepare(&src, &Options::default(), &lim()).unwrap();
    assert!(img.pixels().all(|p| p.0[3] == 0));
}

#[test]
fn svg_doctype_rules() {
    let subset = br#"<?xml version="1.0"?><!DOCTYPE svg [<!ENTITY a "b">]><svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>"#;
    assert_eq!(
        prepare(subset, &Options::default(), &lim())
            .unwrap_err()
            .code(),
        "corrupt"
    );
    let public = br#"<?xml version="1.0"?>
<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd">
<svg version="1.1" xmlns="http://www.w3.org/2000/svg" width="4" height="2"><rect width="4" height="2"/></svg>"#;
    assert_eq!(
        prepare(public, &Options::default(), &lim())
            .unwrap()
            .dimensions(),
        (1024, 512)
    );
}

#[test]
fn svg_honest_tall_document_is_too_many_pixels() {
    let src = svg_doc("width=\"1\" height=\"40000000\"", "");
    assert!(
        probe(&src, &lim()).is_ok(),
        "probe passes the intrinsic size"
    );
    let start = Instant::now();
    let r = prepare(&src, &Options::default(), &lim());
    assert!(matches!(r, Err(ForgeError::TooManyPixels { .. })), "{r:?}");
    assert!(start.elapsed() < Duration::from_secs(1));
}

/// usvg also reads `xml:width`/`xml:height`, which probe ignores (probe sees the 1x1
/// viewBox). The canvas check runs on the usvg tree size, so a tall document trips it.
/// A square one rasterises at `svg_width` (1024x1024), never at its intrinsic size.
#[test]
fn svg_namespaced_size_attrs_trip_canvas_check() {
    let tall = svg_doc(
        "xml:width=\"1\" xml:height=\"100000\" viewBox=\"0 0 1 1\"",
        "",
    );
    assert_eq!(dims(&tall), (Format::Svg, 1, 1));
    let r = prepare(&tall, &Options::default(), &lim());
    assert!(matches!(r, Err(ForgeError::TooManyPixels { .. })), "{r:?}");
    let square = svg_doc(
        "xml:width=\"100000\" xml:height=\"100000\" viewBox=\"0 0 1 1\"",
        "",
    );
    let img = prepare(&square, &Options::default(), &lim()).unwrap();
    assert_eq!(img.dimensions(), (1024, 1024));
    let huge = Options {
        svg_width: Some(16384),
        ..Options::default()
    };
    let small = Limits {
        max_pixels: 1_000_000,
        ..Limits::default()
    };
    assert!(matches!(
        prepare(&square, &huge, &small),
        Err(ForgeError::TooManyPixels {
            pixels: 268_435_456
        })
    ));
}

#[test]
fn svg_use_bomb_cycle_chain_fast_on_small_stack() {
    const K: usize = 90_000;
    let mut bomb = String::from(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20\" height=\"10\"><g id=\"big\">",
    );
    bomb.push_str(&"<x/>".repeat(K));
    bomb.push_str("</g>");
    bomb.push_str(&"<use href=\"#big\" x=\"0\"/>".repeat(K));
    bomb.push_str("</svg>");
    let cycle = br##"<svg xmlns="http://www.w3.org/2000/svg" width="5" height="6"><g id="a"><use href="#b"/></g><g id="b"><use href="#a"/></g></svg>"##.to_vec();
    let mut chain =
        String::from("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"7\" height=\"8\">");
    for i in 0..600 {
        chain.push_str(&format!("<use id=\"u{i}\" href=\"#u{}\"/>", i + 1));
    }
    chain.push_str("<rect id=\"u600\" width=\"1\" height=\"1\"/></svg>");
    // doubling bomb: 30 levels, each group uses the previous one twice
    let mut doubling = String::from(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"7\" height=\"8\"><rect id=\"l0\" width=\"1\" height=\"1\"/>",
    );
    for i in 1..30 {
        doubling.push_str(&format!(
            "<g id=\"l{i}\"><use href=\"#l{0}\"/><use href=\"#l{0}\"/></g>",
            i - 1
        ));
    }
    doubling.push_str("</svg>");
    for (name, input, msg) in [
        ("bomb", bomb.into_bytes(), "svg has too many use elements"),
        ("cycle", cycle, "svg has recursive references"),
        (
            "chain",
            chain.into_bytes(),
            "svg references nest too deeply",
        ),
        ("doubling", doubling.into_bytes(), "svg too complex"),
    ] {
        let (r, took) = on_small_stack(input);
        assert_eq!(r.err(), Some(ForgeError::Corrupt(msg)), "{name}");
        assert!(took < Duration::from_secs(2), "{name}: {took:?}");
    }
}

#[test]
fn svg_deep_nesting_is_refused_and_max_depth_renders_on_small_stack() {
    let mut deep =
        String::from("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\">");
    deep.push_str(&"<g>".repeat(100_000));
    let (r, _) = on_small_stack(deep.into_bytes());
    assert_eq!(r.err(), Some(ForgeError::Corrupt("svg too deeply nested")));

    // Largest accepted shape: lexical depth just under the cap, rendered (not in defs),
    // plus `use` levels on top.
    let mut ok = String::from(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><defs><rect id=\"r\" width=\"10\" height=\"10\" fill=\"red\"/><g id=\"a\"><use href=\"#r\"/></g><g id=\"b\"><use href=\"#a\"/></g></defs>",
    );
    ok.push_str(&"<g opacity=\"0.999\">".repeat(120));
    ok.push_str("<use href=\"#b\"/>");
    ok.push_str(&"</g>".repeat(120));
    ok.push_str("</svg>");
    let opts = Options {
        svg_width: Some(16),
        ..Options::default()
    };
    let (r, took) = on_small_stack_with(ok.into_bytes(), opts);
    let img = r.unwrap();
    assert!(img.get_pixel(8, 8).0[0] > 200, "{:?}", img.get_pixel(8, 8));
    assert!(took < Duration::from_secs(5), "{took:?}");
}

#[test]
fn svg_layer_and_pattern_bombs_are_refused() {
    let mut layers = String::new();
    layers.push_str(&"<g opacity=\"0.5\">".repeat(120));
    layers.push_str("<rect x=\"-1000\" y=\"-1000\" width=\"3000\" height=\"3000\"/>");
    layers.push_str(&"</g>".repeat(120));
    let src = svg_doc("width=\"100\" height=\"100\"", &layers);
    let opts = Options {
        svg_width: Some(4096),
        ..Options::default()
    };
    let start = Instant::now();
    let r = prepare(&src, &opts, &lim());
    assert_eq!(
        r.err(),
        Some(ForgeError::Corrupt("svg too complex to render"))
    );
    assert!(start.elapsed() < Duration::from_secs(2));

    let pattern = svg_doc(
        "width=\"10\" height=\"10\"",
        "<defs><pattern id=\"p\" patternUnits=\"userSpaceOnUse\" width=\"200\" height=\"200\"><rect width=\"1\" height=\"1\"/></pattern></defs><rect width=\"10\" height=\"10\" fill=\"url(#p)\"/>",
    );
    let start = Instant::now();
    let r = prepare(&pattern, &Options::default(), &lim());
    assert_eq!(
        r.err(),
        Some(ForgeError::Corrupt("svg too complex to render"))
    );
    assert!(start.elapsed() < Duration::from_secs(2));
}

#[test]
fn svg_marker_expansion_is_bounded() {
    let mut d = String::from("M0 0");
    for _ in 0..50_000 {
        d.push_str("l1 0");
    }
    let mut marker = String::new();
    for i in 0..60 {
        marker.push_str(&format!("<rect x=\"{i}\" width=\"1\" height=\"1\"/>"));
    }
    let src = svg_doc(
        "width=\"10\" height=\"10\"",
        &format!(
            "<defs><marker id=\"m\">{marker}</marker></defs><path d=\"{d}\" marker-mid=\"url(#m)\"/>"
        ),
    );
    let start = Instant::now();
    let r = prepare(&src, &Options::default(), &lim());
    assert_eq!(r.err(), Some(ForgeError::Corrupt("svg too complex")));
    assert!(start.elapsed() < Duration::from_secs(2));
}
