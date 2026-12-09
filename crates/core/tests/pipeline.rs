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

/// Where the stored top-left corner must appear for each EXIF orientation (stored image
/// 40x20). 1 identity, 2 mirror H, 3 rotate 180, 4 mirror V, 5 transpose, 6 rotate 90 CW,
/// 7 transverse, 8 rotate 270 CW.
#[test]
fn every_exif_orientation_puts_the_corner_in_the_right_place() {
    #[derive(Debug, PartialEq, Clone, Copy)]
    enum Corner {
        TopLeft,
        TopRight,
        BottomLeft,
        BottomRight,
    }
    use Corner::*;
    let expected = [
        (1, (40, 20), TopLeft),
        (2, (40, 20), TopRight),
        (3, (40, 20), BottomRight),
        (4, (40, 20), BottomLeft),
        (5, (20, 40), TopLeft),
        (6, (20, 40), TopRight),
        (7, (20, 40), BottomRight),
        (8, (20, 40), BottomLeft),
    ];
    for (o, size, corner) in expected {
        let src = fixtures::jpeg_marker_with_orientation(40, 20, o);
        let img = prepare(&src, &Options::default(), &lim()).unwrap();
        assert_eq!(img.dimensions(), size, "orientation {o}");
        let (w, h) = size;
        let red = |x: u32, y: u32| {
            let p = img.get_pixel(x, y).0;
            p[0] > 200 && p[1] < 60 && p[2] < 60
        };
        let found: Vec<Corner> = [
            (TopLeft, 2, 2),
            (TopRight, w - 3, 2),
            (BottomLeft, 2, h - 3),
            (BottomRight, w - 3, h - 3),
        ]
        .into_iter()
        .filter(|&(_, x, y)| red(x, y))
        .map(|(c, _, _)| c)
        .collect();
        assert_eq!(found, vec![corner], "orientation {o}");
    }
}

/// Walk JPEG marker segments up to SOS and return their marker bytes.
fn jpeg_markers(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 2;
    while i + 4 <= b.len() && b[i] == 0xFF {
        let m = b[i + 1];
        out.push(m);
        if m == 0xDA {
            break;
        }
        let len = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
        i += 2 + len;
    }
    out
}

#[test]
fn metadata_is_stripped() {
    let sources = [
        ("jpeg", fixtures::jpeg_with_all_metadata()),
        ("png", fixtures::png_with_all_metadata()),
        (
            "jpeg-orientation",
            fixtures::jpeg_with_orientation(40, 20, 6),
        ),
    ];
    // the sources really carry what the test looks for
    let jpeg_src = &sources[0].1;
    assert!(jpeg_markers(jpeg_src).contains(&0xE1) && jpeg_markers(jpeg_src).contains(&0xE2));
    for needle in [&b"iCCP"[..], b"eXIf", b"iTXt", b"tEXt", b"GPS", b"xmpmeta"] {
        assert!(sources[1].1.windows(needle.len()).any(|w| w == needle));
    }
    for (name, src) in &sources {
        for target in [Format::Png, Format::Jpeg, Format::WebP, Format::Tiff] {
            let out = convert(src, &to(target), &lim()).unwrap();
            for needle in [
                &b"Exif"[..],
                b"GPS",
                b"http://ns.adobe.com/xap",
                b"xmpmeta",
                b"iCCP",
                b"eXIf",
                b"tEXt",
                b"iTXt",
                b"zTXt",
                b"ICC_PROFILE",
                b"ICCP",
                b"EXIF",
                b"XMP ",
            ] {
                assert!(
                    !out.windows(needle.len()).any(|w| w == needle),
                    "{name} -> {target:?} output contains {:?}",
                    String::from_utf8_lossy(needle)
                );
            }
            if target == Format::Jpeg {
                let markers = jpeg_markers(&out);
                assert!(
                    !markers.iter().any(|m| (0xE1..=0xEF).contains(m)),
                    "{name}: APPn other than JFIF APP0 in {markers:x?}"
                );
            }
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

/// usvg reads `xml:width`/`xml:height` (XML namespace); since roxmltree 0.21 and the namespace-faithful
/// lookup the probe sees the same size, so the document is judged by its real size at the first gate:
/// a tall one trips the canvas check, a huge square one is refused at the probe.
/// The canvas gate that runs after the probe: `svg_width` times the aspect ratio against `max_pixels`,
/// checked before the pixmap is allocated (a plain 1x1 viewBox passes the probe).
#[test]
fn svg_canvas_gate_runs_after_the_probe() {
    let square = svg_doc("viewBox=\"0 0 1 1\"", "");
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
fn svg_namespaced_size_attrs_follow_usvg() {
    let tall = svg_doc(
        "xml:width=\"1\" xml:height=\"100000\" viewBox=\"0 0 1 1\"",
        "",
    );
    assert_eq!(dims(&tall), (Format::Svg, 1, 100_000));
    let r = prepare(&tall, &Options::default(), &lim());
    assert!(matches!(r, Err(ForgeError::TooManyPixels { .. })), "{r:?}");
    let square = svg_doc(
        "xml:width=\"100000\" xml:height=\"100000\" viewBox=\"0 0 1 1\"",
        "",
    );
    let r = probe(&square, &lim());
    assert!(matches!(r, Err(ForgeError::TooManyPixels { .. })), "{r:?}");
    let r = prepare(&square, &Options::default(), &lim());
    assert!(matches!(r, Err(ForgeError::TooManyPixels { .. })), "{r:?}");
    // an unknown namespace is ignored by usvg, so it must not count: the 1x1 viewBox decides
    let foreign = svg_doc(
        "xmlns:n=\"urn:x\" n:width=\"100000\" n:height=\"100000\" viewBox=\"0 0 1 1\"",
        "",
    );
    assert_eq!(dims(&foreign), (Format::Svg, 1, 1));
    let img = prepare(&foreign, &Options::default(), &lim()).unwrap();
    assert_eq!(img.dimensions(), (1024, 1024));
}

#[test]
fn svg_use_bomb_cycle_chain_fast_on_small_stack() {
    let use_bomb = |k: usize| {
        let mut bomb = String::from(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20\" height=\"10\"><g id=\"big\">",
        );
        bomb.push_str(&"<x/>".repeat(k));
        bomb.push_str("</g>");
        bomb.push_str(&"<use href=\"#big\" x=\"0\"/>".repeat(k));
        bomb.push_str("</svg>");
        bomb
    };
    // the original 90k-use bomb (2.5 MB) is now refused by the 2 MiB SVG cap first
    let (r, _) = on_small_stack(use_bomb(90_000).into_bytes());
    assert_eq!(r.err(), Some(ForgeError::Corrupt("svg too large")));
    let bomb = use_bomb(50_000);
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
        svg_width: Some(3000),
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

// ---- fix round 1: AVIF cap ----

#[test]
fn avif_encode_is_capped_at_16_megapixels() {
    // convert: refused from the header, before decoding (this IDAT could not decode)
    let big = fixtures::png_with_header_dims(4001, 4001);
    let start = Instant::now();
    assert_eq!(
        convert(&big, &to(Format::Avif), &lim()),
        Err(ForgeError::Encode("image too large for avif"))
    );
    assert!(start.elapsed() < Duration::from_secs(1));
    // a resize box that brings it under the cap is fine for the pre-check
    let boxed = Options {
        target: Format::Avif,
        max_width: Some(100),
        ..Options::default()
    };
    assert_eq!(convert(&big, &boxed, &lim()).unwrap_err().code(), "corrupt");
    // the caller's pixel limit still applies first
    let small = Limits {
        max_pixels: 100,
        ..Limits::default()
    };
    assert_eq!(
        convert(
            &fixtures::png(11, 10, [1, 2, 3, 255]),
            &to(Format::Avif),
            &small
        ),
        Err(ForgeError::TooManyPixels { pixels: 110 })
    );
    // encode() itself refuses
    let img = image::RgbaImage::new(4001, 4001);
    let start = Instant::now();
    assert_eq!(
        encode(&img, &to(Format::Avif)),
        Err(ForgeError::Encode("image too large for avif"))
    );
    assert!(start.elapsed() < Duration::from_secs(1));
    // small images still encode
    let ok = convert(
        &fixtures::png(8, 8, [1, 2, 3, 255]),
        &to(Format::Avif),
        &lim(),
    )
    .unwrap();
    assert_eq!(&ok[4..12], b"ftypavif");
}

// ---- fix round 1: SVG CPU bounds ----

fn svg_fast_err(name: &str, src: String, opts: Options, msg: &'static str) {
    let (r, took) = on_small_stack_with(src.into_bytes(), opts);
    assert_eq!(r.err(), Some(ForgeError::Corrupt(msg)), "{name}");
    assert!(took < Duration::from_secs(2), "{name}: {took:?}");
}

fn svg_renders(name: &str, src: String, opts: Options) -> image::RgbaImage {
    let (r, took) = on_small_stack_with(src.into_bytes(), opts);
    assert!(took < Duration::from_secs(10), "{name}: {took:?}");
    r.unwrap_or_else(|e| panic!("{name}: {e:?}"))
}

const SVG100: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 100 100\">";

#[test]
fn svg_filter_cpu_bombs_are_refused() {
    let too = "svg too complex to render";
    svg_fast_err(
        "turbulence",
        format!(
            "{SVG100}<filter id=\"f\"><feTurbulence baseFrequency=\"0.05\" numOctaves=\"1000000000\"/></filter><rect width=\"100\" height=\"100\" filter=\"url(#f)\"/></svg>"
        ),
        Options::default(),
        too,
    );
    svg_fast_err(
        "morphology",
        format!(
            "{SVG100}<filter id=\"f\"><feMorphology operator=\"dilate\" radius=\"1000\"/></filter><rect width=\"100\" height=\"100\" fill=\"red\" filter=\"url(#f)\"/></svg>"
        ),
        Options::default(),
        too,
    );
    svg_fast_err(
        "morphology r4",
        format!(
            "{SVG100}<filter id=\"f\"><feMorphology operator=\"dilate\" radius=\"4\"/></filter><rect width=\"100\" height=\"100\" fill=\"red\" filter=\"url(#f)\"/></svg>"
        ),
        Options::default(),
        too,
    );
    let kernel = vec!["1"; 40 * 40].join(" ");
    svg_fast_err(
        "convolve",
        format!(
            "{SVG100}<filter id=\"f\"><feConvolveMatrix order=\"40\" kernelMatrix=\"{kernel}\"/></filter><rect width=\"100\" height=\"100\" fill=\"red\" filter=\"url(#f)\"/></svg>"
        ),
        Options::default(),
        too,
    );
}

#[test]
fn svg_normal_filters_still_render() {
    let opts = Options {
        svg_width: Some(256),
        ..Options::default()
    };
    svg_renders(
        "blur",
        format!(
            "{SVG100}<filter id=\"f\"><feGaussianBlur stdDeviation=\"2\"/></filter><rect x=\"10\" y=\"10\" width=\"80\" height=\"80\" fill=\"red\" filter=\"url(#f)\"/></svg>"
        ),
        opts.clone(),
    );
    svg_renders(
        "turbulence 4",
        format!(
            "{SVG100}<filter id=\"f\"><feTurbulence baseFrequency=\"0.05\" numOctaves=\"4\"/></filter><rect width=\"100\" height=\"100\" filter=\"url(#f)\"/></svg>"
        ),
        opts.clone(),
    );
    svg_renders(
        "morphology 1",
        format!(
            "{SVG100}<filter id=\"f\"><feMorphology operator=\"dilate\" radius=\"0.5\"/></filter><rect x=\"40\" y=\"40\" width=\"20\" height=\"20\" fill=\"red\" filter=\"url(#f)\"/></svg>"
        ),
        opts.clone(),
    );
    svg_renders(
        "convolve 3",
        format!(
            "{SVG100}<filter id=\"f\"><feConvolveMatrix order=\"3\" kernelMatrix=\"0 1 0 1 1 1 0 1 0\"/></filter><rect x=\"40\" y=\"40\" width=\"20\" height=\"20\" fill=\"red\" filter=\"url(#f)\"/></svg>"
        ),
        opts,
    );
}

#[test]
fn svg_canvas_is_capped_at_16_megapixels() {
    // viewBox 1x47 at the default width: 1024x48128 (49 MP) is over the SVG cap
    let tall = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 1 47\">{}</svg>",
        "<path d=\"M0 0L1 0L0.5 47Z\" fill=\"#f00\" fill-opacity=\"0.5\"/>".repeat(200)
    );
    let (r, took) = on_small_stack(tall.into_bytes());
    assert_eq!(
        r.err(),
        Some(ForgeError::TooManyPixels { pixels: 49_283_072 })
    );
    assert!(took < Duration::from_secs(2), "{took:?}");
    // 1024 x 15625 = 16,000,000 is exactly at the cap and renders
    let ok = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 1024 15625\"><rect width=\"10\" height=\"10\"/></svg>".to_string();
    assert_eq!(
        svg_renders("at cap", ok, Options::default()).dimensions(),
        (1024, 15625)
    );
}

#[test]
fn svg_fill_area_is_bounded() {
    let paths = |n: usize| {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 1 1\">{}</svg>",
            "<path d=\"M0 0L1 0L0.5 1Z\" fill=\"#f00\" fill-opacity=\"0.5\"/>".repeat(n)
        )
    };
    svg_fast_err(
        "10k full-canvas paths",
        paths(10_000),
        Options::default(),
        "svg too complex to render",
    );
    // control: an icon-like drawing with a handful of overlapping shapes
    let img = svg_renders("icon", paths(10), Options::default());
    assert!(img.get_pixel(512, 10).0[3] > 200);
}

#[test]
fn svg_dash_count_is_bounded() {
    let dashed = format!(
        "{SVG100}{}</svg>",
        "<path d=\"M0 0L100000 0\" stroke=\"#000\" stroke-dasharray=\"0.05\"/>".repeat(1000)
    );
    svg_fast_err(
        "dash bomb",
        dashed,
        Options::default(),
        "svg too complex to render",
    );
    let single = format!(
        "{SVG100}<path d=\"M0 0L100000 0\" stroke=\"#000\" stroke-dasharray=\"0.05\"/></svg>"
    );
    svg_fast_err(
        "one dash bomb",
        single,
        Options::default(),
        "svg too complex to render",
    );
    // control: an ordinary dashed outline
    let ok = format!(
        "{SVG100}<rect x=\"10\" y=\"10\" width=\"80\" height=\"80\" fill=\"none\" stroke=\"#000\" stroke-width=\"2\" stroke-dasharray=\"4 2\"/></svg>"
    );
    svg_renders("dashed rect", ok, Options::default());
}

#[test]
fn svg_css_rules_are_bounded() {
    let css = |rules: usize, elems: usize| {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 1 1\"><style>{}</style>{}</svg>",
            "*{fill:red}".repeat(rules),
            "<g/>".repeat(elems)
        )
    };
    svg_fast_err(
        "8000 x 8000",
        css(8000, 8000),
        Options::default(),
        "svg stylesheet too complex",
    );
    svg_fast_err(
        "2000 x 6000",
        css(2000, 6000),
        Options::default(),
        "svg stylesheet too complex",
    );
    // control: a normal style sheet
    let ok = format!(
        "{SVG100}<style>.a{{fill:red}} rect{{stroke:none}}</style><rect class=\"a\" width=\"100\" height=\"100\"/></svg>"
    );
    let img = svg_renders("css", ok, Options::default());
    assert_eq!(img.get_pixel(5, 5).0, [255, 0, 0, 255]);
}

// ---- fix round 1: streaming resize ----

#[test]
fn resize_keeps_colour_and_has_no_dark_halo() {
    // left half opaque white, right half fully transparent BLACK
    let src = image::RgbaImage::from_fn(64, 32, |x, _| {
        if x < 32 {
            image::Rgba([255, 255, 255, 255])
        } else {
            image::Rgba([0, 0, 0, 0])
        }
    });
    let opts = Options {
        max_width: Some(16),
        ..Options::default()
    };
    let out = prepare_rgba(src.into_raw(), 64, 32, &opts, &lim()).unwrap();
    assert_eq!(out.dimensions(), (16, 8));
    for p in out.pixels() {
        if p.0[3] > 0 {
            // premultiplied resampling: visible pixels stay white, never grey
            assert!(p.0[..3].iter().all(|&c| c >= 250), "{p:?}");
        }
    }
    assert_eq!(out.get_pixel(2, 4).0, [255, 255, 255, 255]);
    assert_eq!(out.get_pixel(13, 4).0[3], 0);
    // a solid colour stays exactly that colour
    let solid = prepare_rgba(vec![37; 300 * 200 * 4], 300, 200, &opts, &lim()).unwrap();
    assert_eq!(solid.dimensions(), (16, 11));
    assert!(
        solid.pixels().all(|p| p.0 == [37, 37, 37, 37]),
        "{:?}",
        solid.get_pixel(0, 0)
    );
}

// ---- fix round 2: feMerge, CSS selectors, gradient stops, SVG size ----

const SVG_H: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" viewBox=\"0 0 100 100\">";

fn filtered(prims: &str) -> String {
    format!(
        "{SVG_H}<filter id=\"f\" x=\"0\" y=\"0\" width=\"1\" height=\"1\">{prims}</filter><rect width=\"100\" height=\"100\" fill=\"red\" filter=\"url(#f)\"/></svg>"
    )
}

#[test]
fn svg_merge_nodes_are_charged_per_input() {
    for n in [1000usize, 100_000] {
        let m = "<feMergeNode/>".repeat(n);
        svg_fast_err(
            "merge",
            filtered(&format!("<feMerge>{m}</feMerge>")),
            Options::default(),
            "svg too complex to render",
        );
    }
    let img = svg_renders(
        "merge 3",
        filtered(
            "<feFlood flood-color=\"blue\" result=\"b\"/><feMerge><feMergeNode in=\"b\"/><feMergeNode in=\"SourceGraphic\"/><feMergeNode in=\"SourceGraphic\"/></feMerge>",
        ),
        Options::default(),
    );
    assert_eq!(img.get_pixel(500, 500).0, [255, 0, 0, 255]);
}

fn css_exp(stars: usize, depth: usize) -> String {
    let mut s = String::from(SVG_H);
    s.push_str(&format!(
        "<style>nope {}{{fill:red}}</style>",
        "* ".repeat(stars)
    ));
    s.push_str(&"<g>".repeat(depth));
    s.push_str("<rect width=\"1\" height=\"1\"/>");
    s.push_str(&"</g>".repeat(depth));
    s.push_str("</svg>");
    s
}

#[test]
fn svg_css_selectors_are_bounded() {
    let too = "svg stylesheet too complex";
    svg_fast_err("descendant x4", css_exp(4, 120), Options::default(), too);
    svg_fast_err("descendant x5", css_exp(5, 120), Options::default(), too);
    // 3 combinators is allowed per selector, but many of them cost depth^3 each
    let many = format!(
        "{SVG_H}<style>{}</style>{}<rect width=\"1\" height=\"1\"/>{}</svg>",
        "nope * * *{fill:red}".repeat(500),
        "<g>".repeat(120),
        "</g>".repeat(120)
    );
    svg_fast_err("descendant cost", many, Options::default(), too);
    let list = format!(
        "{SVG_H}<style>{}rect{{fill:red}}</style>{}</svg>",
        "rect,".repeat(50_000),
        "<rect width=\"1\" height=\"1\"/>".repeat(5000)
    );
    svg_fast_err("selector list", list, Options::default(), too);
    let big = format!("{SVG_H}<style>/*{}*/</style></svg>", "x".repeat(300 << 10));
    svg_fast_err("style text", big, Options::default(), too);
    // control: an ordinary style sheet
    let mut rules = String::new();
    for i in 0..12 {
        rules.push_str(&format!(".c{i}{{stroke:none}} "));
    }
    let ok = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 100 100\"><style>{rules} svg .a > .b{{fill:#00f}} g rect{{fill:#f00}} .x, .y {{opacity:1}} rect:first-child{{stroke:none}}</style><g><rect width=\"50\" height=\"100\"/></g><g class=\"a\"><rect class=\"b\" x=\"50\" width=\"50\" height=\"100\"/></g></svg>"
    );
    let img = svg_renders("css control", ok, Options::default());
    assert_eq!(img.get_pixel(100, 500).0, [255, 0, 0, 255]);
    assert_eq!(img.get_pixel(900, 500).0, [0, 0, 255, 255]);
}

#[test]
fn svg_gradient_stops_are_bounded() {
    let too = "svg gradient too complex";
    let distinct = |n: usize, rects: usize| {
        let mut st = String::new();
        for i in 0..n {
            st.push_str(&format!(
                "<stop offset=\"{}\" stop-color=\"{}\"/>",
                i as f64 / n as f64,
                if i % 2 == 0 { "red" } else { "blue" }
            ));
        }
        format!(
            "{SVG_H}<linearGradient id=\"g\">{st}</linearGradient>{}</svg>",
            "<rect width=\"100\" height=\"100\" fill=\"url(#g)\"/>".repeat(rects)
        )
    };
    svg_fast_err(
        "10k stops x 19 rects",
        distinct(10_000, 19),
        Options::default(),
        too,
    );
    svg_fast_err("300 stops", distinct(300, 1), Options::default(), too);
    let eq = format!(
        "{SVG_H}<linearGradient id=\"g\">{}</linearGradient><rect width=\"100\" height=\"100\" fill=\"url(#g)\"/></svg>",
        "<stop/>".repeat(190_000)
    );
    svg_fast_err("190k equal stops", eq, Options::default(), too);
    // many gradients, each small, but too many stops in total
    let mut total = String::from(SVG_H);
    for g in 0..20 {
        total.push_str(&format!(
            "<radialGradient id=\"g{g}\">{}</radialGradient>",
            "<stop offset=\"0\"/><stop offset=\"1\"/>".repeat(120)
        ));
    }
    total.push_str("</svg>");
    svg_fast_err("total stops", total, Options::default(), too);
    // control: an 8-stop gradient
    let ok = distinct(8, 1);
    let img = svg_renders("8 stops", ok, Options::default());
    assert_eq!(img.get_pixel(0, 500).0[3], 255);
}

#[test]
fn svg_source_size_is_capped_at_2_mib() {
    let big = format!(
        "{SVG_H}<!--{}--><rect width=\"1\" height=\"1\"/></svg>",
        "x".repeat(2 << 20)
    );
    let start = Instant::now();
    let r = prepare(big.as_bytes(), &Options::default(), &lim());
    assert_eq!(r.err(), Some(ForgeError::Corrupt("svg too large")));
    assert!(start.elapsed() < Duration::from_secs(1));
    // just under the cap is fine
    let ok = format!(
        "{SVG_H}<!--{}--><rect width=\"1\" height=\"1\"/></svg>",
        "x".repeat((2 << 20) - 400)
    );
    assert!(prepare(ok.as_bytes(), &Options::default(), &lim()).is_ok());
}

// ---- fix round 3: strict CSS allow-list ----

fn css_deep(style: &str, depth: usize) -> String {
    format!(
        "{SVG_H}<style>{style}</style>{}<rect width=\"1\" height=\"1\"/>{}</svg>",
        "<g>".repeat(depth),
        "</g>".repeat(depth)
    )
}

const STYLE_TOO: &str = "svg stylesheet too complex";

#[test]
fn svg_css_quote_desync_is_refused() {
    let hostile = "nope * * * * * *{fill:red}";
    for (name, sheet) in [
        ("double quote", format!("a\"{{}} {hostile} b\"{{}}")),
        ("single quote", format!("a'{{}} {hostile} b'{{}}")),
        ("escaped quote", format!("a\\\"{{}} {hostile} b\"{{}}")),
        ("decl quote", format!("x{{a:\"}} {hostile} y{{b:\"}}")),
        ("import brace", format!("@import \"{{\"; {hostile} ")),
        ("bracket quote", format!("a[b=\"]\"] {{}} {hostile} ")),
        ("unclosed attr", format!("a[b=\"x\"{{}} {hostile} c\"{{}}")),
        (
            "comment in selector",
            "nope /**/ * /**/ * /**/ * /**/ *{fill:red}".to_string(),
        ),
        (
            "keyframes",
            "@keyframes k { from { opacity: 0 } }".to_string(),
        ),
        (
            "supports",
            "@supports (fill: red) { .a { fill: red } }".to_string(),
        ),
        ("charset", "@charset \"utf-8\";".to_string()),
        (
            "media quote",
            "@media screen { .a { font-family: \"x\" } }".to_string(),
        ),
        (
            "media unbalanced",
            "@media screen { .a { fill: red }".to_string(),
        ),
        (
            "media semicolon prelude",
            "@media screen; .a { fill: red }".to_string(),
        ),
        (
            "media too deep",
            "@media a { b { c { d { e { } } } } }".to_string(),
        ),
        (
            // raw brace counting (like simplecss) ends the block inside the comment,
            // and what follows is not valid CSS
            "media brace in comment",
            "@media a { /* } */ .x{fill:red} }".to_string(),
        ),
        ("tilde", "a ~ b{fill:red}".to_string()),
        (
            "functional pseudo",
            "rect:nth-child(2n+1){fill:red}".to_string(),
        ),
        ("unicode", "r\u{e9}ct{fill:red}".to_string()),
        ("unbalanced", ".a{fill:red".to_string()),
    ] {
        let start = Instant::now();
        let r = prepare(
            css_deep(&sheet, 120).as_bytes(),
            &Options::default(),
            &lim(),
        );
        assert_eq!(r.err(), Some(ForgeError::Corrupt(STYLE_TOO)), "{name}");
        assert!(start.elapsed() < Duration::from_secs(2), "{name}");
    }
    // a style element with two text children (split by an XML comment) is refused
    let split = format!("{SVG_H}<style>.a{{fill:red}}<!-- x -->.b{{fill:blue}}</style></svg>");
    assert_eq!(
        prepare(split.as_bytes(), &Options::default(), &lim()).err(),
        Some(ForgeError::Corrupt(STYLE_TOO))
    );
}

#[test]
fn svg_css_declaration_work_is_bounded() {
    let decls = |decl: &str, n: usize, elems: usize| {
        format!(
            "{SVG_H}<style>*{{{}}}</style>{}</svg>",
            decl.repeat(n),
            "<g/>".repeat(elems)
        )
    };
    svg_fast_err(
        "fill x28k, 10k g",
        decls("fill:red;", 28_000, 10_000),
        Options::default(),
        STYLE_TOO,
    );
    svg_fast_err(
        "fill x28k, 100k g",
        decls("fill:red;", 28_000, 100_000),
        Options::default(),
        STYLE_TOO,
    );
    svg_fast_err(
        "font x23k, 10k g",
        decls("font:1px a;", 23_000, 10_000),
        Options::default(),
        STYLE_TOO,
    );
    // within the declaration count but weighted shorthands times elements
    svg_fast_err(
        "font x500, 2k g",
        decls("font:1px a;", 500, 2_000),
        Options::default(),
        STYLE_TOO,
    );
    let clone = format!(
        "{SVG_H}<style>{}*{{{}}}</style><g/></svg>",
        "*,".repeat(200),
        "a:b;".repeat(60_000)
    );
    svg_fast_err("list clone", clone, Options::default(), STYLE_TOO);
}

const ILLUSTRATOR: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<svg id="Layer_1" data-name="Layer 1" xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 512 512">
  <defs>
    <style>
      .cls-1 {
        fill: url(#linear-gradient);
      }

      .cls-2, .cls-3 {
        fill: #fff;
      }

      .cls-4 {
        fill: #1d1d1b;
      }

      .cls-3 {
        opacity: .5;
      }

      .cls-5 {
        fill: none;
        stroke: #e30613;
        stroke-miterlimit: 10;
        stroke-width: 4px;
      }

      .cls-6 {
        clip-path: url(#clippath);
      }
    </style>
    <clipPath id="clippath">
      <rect class="cls-2" x="32" y="32" width="448" height="448" rx="64" ry="64"/>
    </clipPath>
    <linearGradient id="linear-gradient" x1="0" y1="256" x2="512" y2="256" gradientUnits="userSpaceOnUse">
      <stop offset="0" stop-color="#009fe3"/>
      <stop offset=".5" stop-color="#312783"/>
      <stop offset="1" stop-color="#e6007e"/>
    </linearGradient>
  </defs>
  <g class="cls-6">
    <rect class="cls-1" width="512" height="512"/>
    <circle class="cls-3" cx="256" cy="256" r="160"/>
    <path class="cls-4" d="M176,176h160v160h-160z"/>
    <path class="cls-5" d="M64,448L448,64"/>
  </g>
</svg>"##;

/// Inkscape-style sheet: `@import`, `@font-face`, namespace selectors, attribute
/// selectors with a quoted value, `:first-child`, comments, all inside CDATA. (The
/// reviewer's sample also had `@media print`, which the strict parser refuses.)
const INKSCAPE: &str = r##"<?xml version="1.0" encoding="UTF-8" standalone="no"?>
<!-- Created with Inkscape (http://www.inkscape.org/) -->
<svg width="210mm" height="148mm" viewBox="0 0 210 148" version="1.1" id="svg5"
   inkscape:version="1.3 (0e150ed6c4, 2023-07-21)" sodipodi:docname="drawing.svg"
   xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape"
   xmlns:sodipodi="http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd"
   xmlns:xlink="http://www.w3.org/1999/xlink"
   xmlns="http://www.w3.org/2000/svg" xmlns:svg="http://www.w3.org/2000/svg">
  <sodipodi:namedview id="namedview7" pagecolor="#ffffff" bordercolor="#000000" inkscape:document-units="mm"/>
  <defs id="defs2">
    <style type="text/css" id="style1"><![CDATA[
      /* Inkscape stylesheet */
      @import url("theme.css");
      @font-face { font-family: "Roboto"; src: url("data:font/woff2;base64,AAAA") format("woff2"); }
      svg|rect.hl, svg|circle.hl { stroke: #ff0000; stroke-width: 0.5; }
      #layer1 > g path:first-child { fill-opacity: 0.9; }
      [inkscape|label="Layer 1"] path { stroke-linejoin: round; }
      g rect { stroke: none }
      svg .a > .b { fill: #0000ff; }
    ]]></style>
    <linearGradient inkscape:collect="always" id="linearGradient1">
      <stop style="stop-color:#ffcc00;stop-opacity:1;" offset="0" id="stop1"/>
      <stop style="stop-color:#ffcc00;stop-opacity:0;" offset="1" id="stop2"/>
    </linearGradient>
    <radialGradient inkscape:collect="always" xlink:href="#linearGradient1" id="radialGradient3"
       cx="105" cy="74" fx="105" fy="74" r="60" gradientUnits="userSpaceOnUse"/>
    <filter style="color-interpolation-filters:sRGB" inkscape:label="Drop Shadow" id="filter1" x="-0.2" y="-0.2" width="1.4" height="1.4">
      <feFlood flood-opacity="0.5" flood-color="rgb(0,0,0)" result="flood"/>
      <feComposite in="flood" in2="SourceGraphic" operator="in" result="composite1"/>
      <feGaussianBlur in="composite1" stdDeviation="2" result="blur"/>
      <feOffset dx="2" dy="2" result="offset"/>
      <feComposite in="SourceGraphic" in2="offset" operator="over" result="composite2"/>
    </filter>
  </defs>
  <g inkscape:label="Layer 1" inkscape:groupmode="layer" id="layer1">
    <rect style="fill:url(#radialGradient3);stroke:none" id="rect1" width="210" height="148" x="0" y="0"/>
    <g id="g1">
      <path style="fill:#3366cc;stroke:#000000;stroke-width:0.5;filter:url(#filter1)" d="M 40,30 L 90,30 L 65,80 Z" id="path1"/>
      <circle class="hl" cx="150" cy="70" r="30" style="fill:#99cc33" id="circle1"/>
    </g>
    <g class="a"><rect class="b" x="0" y="130" width="20" height="18"/></g>
  </g>
</svg>"##;

/// Figma-style export: no style sheet, 150 drop-shadow cards with gradients and a clip.
fn figma_like() -> String {
    let mut s = String::from(
        "<svg width=\"1440\" height=\"900\" viewBox=\"0 0 1440 900\" fill=\"none\" xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\">\n<g clip-path=\"url(#clip0_1_2)\">\n<rect width=\"1440\" height=\"900\" fill=\"white\"/>\n",
    );
    for i in 0..150 {
        let (x, y) = (40 + (i % 15) * 92, 40 + (i / 15) * 84);
        s.push_str(&format!(
            "<g filter=\"url(#filter{}_d_1_2)\"><rect x=\"{x}\" y=\"{y}\" width=\"80\" height=\"72\" rx=\"8\" fill=\"url(#paint{}_linear_1_2)\"/></g>\n<path d=\"M{} {}H{}\" stroke=\"#1E1E1E\" stroke-opacity=\"0.6\" stroke-width=\"2\" stroke-linecap=\"round\"/>\n",
            i % 3,
            i % 4,
            x + 10,
            y + 20,
            x + 70
        ));
    }
    s.push_str("</g><defs>\n");
    for f in 0..3 {
        s.push_str(&format!("<filter id=\"filter{f}_d_1_2\" x=\"-4\" y=\"0\" width=\"100\" height=\"100\" filterUnits=\"userSpaceOnUse\" color-interpolation-filters=\"sRGB\"><feFlood flood-opacity=\"0\" result=\"BackgroundImageFix\"/><feColorMatrix in=\"SourceAlpha\" type=\"matrix\" values=\"0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 127 0\" result=\"hardAlpha\"/><feOffset dy=\"4\"/><feGaussianBlur stdDeviation=\"2\"/><feComposite in2=\"hardAlpha\" operator=\"out\"/><feColorMatrix type=\"matrix\" values=\"0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0.25 0\"/><feBlend mode=\"normal\" in2=\"BackgroundImageFix\" result=\"effect1_dropShadow_1_2\"/><feBlend mode=\"normal\" in=\"SourceGraphic\" in2=\"effect1_dropShadow_1_2\" result=\"shape\"/></filter>\n"));
    }
    for p in 0..4 {
        s.push_str(&format!("<linearGradient id=\"paint{p}_linear_1_2\" x1=\"0\" y1=\"0\" x2=\"80\" y2=\"72\" gradientUnits=\"userSpaceOnUse\"><stop stop-color=\"#7B61FF\"/><stop offset=\"0.5\" stop-color=\"#2F80ED\"/><stop offset=\"1\" stop-color=\"#56CCF2\"/></linearGradient>\n"));
    }
    s.push_str("<clipPath id=\"clip0_1_2\"><rect width=\"1440\" height=\"900\" fill=\"white\"/></clipPath></defs></svg>");
    s
}

#[test]
fn svg_editor_exports_still_render() {
    let img = svg_renders("illustrator", ILLUSTRATOR.to_string(), Options::default());
    assert_eq!(img.dimensions(), (1024, 1024));
    // the .cls-4 square (off the red diagonal) is #1d1d1b
    assert_eq!(img.get_pixel(400, 600).0, [0x1d, 0x1d, 0x1b, 255]);
    let img = svg_renders("inkscape", INKSCAPE.to_string(), Options::default());
    // `svg .a > .b` paints the bottom-left rect blue
    assert_eq!(img.get_pixel(30, 650).0, [0, 0, 255, 255]);
    svg_renders("figma", figma_like(), Options::default());
    // a dozen class rules with comments, `g rect`, `:first-child`
    let mut sheet = String::from("/* palette */\n");
    for i in 0..12 {
        sheet.push_str(&format!(
            ".c{i} {{ fill: #{i:02x}0000; stroke: none }} /* rule {i} */\n"
        ));
    }
    sheet.push_str("g rect:first-child { stroke-width: 2px } svg .a > .b { fill: #00ff00 }");
    let doc = format!(
        "{SVG_H}<style>{sheet}</style><g><rect class=\"c3\" width=\"50\" height=\"100\"/></g><g class=\"a\"><rect class=\"b\" x=\"50\" width=\"50\" height=\"100\"/></g></svg>"
    );
    let img = svg_renders("classes", doc, Options::default());
    assert_eq!(img.get_pixel(100, 500).0, [3, 0, 0, 255]);
    assert_eq!(img.get_pixel(900, 500).0, [0, 255, 0, 255]);
}

/// Deterministic fuzz: mutated style sheets on a depth-120 document never panic and
/// always answer quickly.
#[test]
fn svg_css_mutations_never_hang_or_panic() {
    let bases = [
        ".cls-1{fill:#fff} .cls-2, .cls-3{opacity:.5}",
        "#layer1 > g path:first-child { fill-opacity: 0.9; }",
        "[inkscape|label=\"x\"] path{stroke:red} svg|rect.hl{stroke:#f00}",
        "@import url(\"a.css\"); @font-face { font-family: \"R\" } g rect{fill:red}",
        "nope * * *{fill:red}",
        "*{font:1px a;marker:url(#m)}",
    ];
    let inserts = [
        "\"",
        "'",
        "\\",
        "{",
        "}",
        "@",
        "/*",
        "*/",
        " ",
        ">",
        "+",
        "~",
        ",",
        ";",
        ":",
        "*",
        "\u{e9}",
        "[",
        "]",
        "(",
        ")",
        "@media x{",
        "* * * *",
        "|",
        "#",
        ".",
    ];
    let mut seed = 0x9E37_79B9u32;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize
    };
    let opts = Options {
        svg_width: Some(16),
        ..Options::default()
    };
    let mut slowest = Duration::ZERO;
    for _ in 0..3000 {
        let mut s = bases[next() % bases.len()].to_string();
        for _ in 0..(1 + next() % 4) {
            let at = next() % (s.len() + 1);
            let at = (0..=at).rev().find(|&i| s.is_char_boundary(i)).unwrap_or(0);
            match next() % 3 {
                0 => s.insert_str(at, inserts[next() % inserts.len()]),
                1 => {
                    let end = (at + 1 + next() % 4).min(s.len());
                    if s.is_char_boundary(end) {
                        s.replace_range(at..end, "");
                    }
                }
                _ => {
                    let piece = s[at..].chars().take(8).collect::<String>();
                    s.insert_str(at, &piece);
                }
            }
        }
        let doc = css_deep(&s, 120);
        let start = Instant::now();
        let _ = prepare(doc.as_bytes(), &opts, &lim());
        slowest = slowest.max(start.elapsed());
    }
    assert!(slowest < Duration::from_secs(5), "slowest {slowest:?}");
}

/// `@media` blocks are skipped exactly like simplecss skips them (raw brace counting from
/// the `{` after the prelude to the matching `}`), so their rules are never applied.
#[test]
fn svg_css_media_blocks_are_skipped_like_simplecss() {
    // the Inkscape export's `@media print` line now renders
    let export = INKSCAPE.replace(
        "g rect { stroke: none }",
        "g rect { stroke: none }
      @media print { .noprint { display: none } }",
    );
    assert!(export.contains("@media print"));
    let img = svg_renders("inkscape with @media", export, Options::default());
    assert_eq!(img.get_pixel(30, 650).0, [0, 0, 255, 255]);
    // a hostile rule inside @media costs nothing and is not applied
    let hostile = css_deep(
        "@media screen { nope * * * * * *{fill:red} rect{fill:#00ff00} }",
        120,
    );
    let start = Instant::now();
    let img = prepare(hostile.as_bytes(), &Options::default(), &lim()).unwrap();
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "{:?}",
        start.elapsed()
    );
    let plain = prepare(css_deep("", 120).as_bytes(), &Options::default(), &lim()).unwrap();
    assert_eq!(
        img.as_raw(),
        plain.as_raw(),
        "rules inside @media must not apply"
    );
    assert_eq!(img.get_pixel(5, 5).0, [0, 0, 0, 255]);
    // nesting up to 4 levels; braces inside comments are counted raw, like simplecss
    let nested = css_deep(
        "@media a { b { c { d { } } } /* { } */ } rect{fill:#00ff00}",
        3,
    );
    let img = prepare(nested.as_bytes(), &Options::default(), &lim()).unwrap();
    assert_eq!(img.get_pixel(5, 5).0, [0, 255, 0, 255]);
}

// ---- fix round 4: byte-level declaration bounds and strict value grammar ----

#[test]
fn svg_css_value_desync_reproducers_are_refused_fast() {
    for (name, src) in fixtures::value_desync_reproducers() {
        // best of three, so other tests running in parallel do not make this flaky
        let mut best = Duration::MAX;
        for _ in 0..3 {
            let (r, took) = on_small_stack(src.clone().into_bytes());
            assert_eq!(r.err(), Some(ForgeError::Corrupt(STYLE_TOO)), "{name}");
            best = best.min(took);
        }
        // other tests render in parallel here; the 50 ms bound is asserted in
        // pipeline_alloc.rs, whose tests run one at a time
        assert!(best < Duration::from_millis(250), "{name}: {best:?}");
    }
}

/// Caps that hold whatever simplecss makes of the declarations: ':' bytes, selector
/// bound (',' + '{' + 1), their product, and declarations x selectors x elements.
#[test]
fn svg_css_byte_level_caps() {
    let doc = |style: String, elems: usize| {
        format!(
            "{SVG_H}<style>{style}</style>{}</svg>",
            "<g/>".repeat(elems)
        )
    };
    // more than 4000 ':' bytes, even on a single element
    svg_fast_err(
        "4001 declarations",
        doc(format!("g{{{}}}", "a:b;".repeat(4001)), 1),
        Options::default(),
        STYLE_TOO,
    );
    // ':' inside comments and @media bodies count too (conservative)
    svg_fast_err(
        "colons in comments",
        doc(format!("/*{}*/g{{fill:red}}", ":".repeat(4001)), 1),
        Options::default(),
        STYLE_TOO,
    );
    // more than 2000 for ',' + '{' + 1
    svg_fast_err(
        "selector bound",
        doc(format!("{}g{{fill:red}}", "g,".repeat(2000)), 1),
        Options::default(),
        STYLE_TOO,
    );
    // within both caps, but 601 selectors x 2000 declarations would be cloned
    svg_fast_err(
        "list clone",
        doc(
            format!("{}g{{{}}}", "g,".repeat(599), "a:b;".repeat(2000)),
            1,
        ),
        Options::default(),
        STYLE_TOO,
    );
    // every declaration of every selector may apply to every element: 900 selectors x
    // 1000 declarations x 9000 elements (each byte-level cap alone would allow it)
    svg_fast_err(
        "selector multiplicity",
        doc(
            format!("{}*{{{}}}", "*,".repeat(899), "fill:red;".repeat(1000)),
            9000,
        ),
        Options::default(),
        STYLE_TOO,
    );
    // `font` weighs 14 and `marker` 3 (usvg expands them)
    svg_fast_err(
        "font shorthands",
        doc(format!("*{{{}}}", "font:1px a;".repeat(400)), 2000),
        Options::default(),
        STYLE_TOO,
    );
    svg_fast_err(
        "marker shorthands",
        doc(format!("*{{{}}}", "marker:none;".repeat(400)), 3000),
        Options::default(),
        STYLE_TOO,
    );
    // the same number of longhands is fine
    svg_renders(
        "font longhands",
        doc(format!("*{{{}}}", "font-size:1px;".repeat(400)), 2000),
        Options::default(),
    );
}

#[test]
fn svg_css_strict_value_grammar_refusals() {
    for (name, sheet) in [
        ("star in value", ".a{fill:red *x:y}"),
        ("star in calc", ".a{width:calc(2*3)}"),
        ("bare bang", ".a{fill:red!}"),
        ("bang word", ".a{fill:red !imp}"),
        ("bang twice", ".a{fill:red !important !important}"),
        ("bang then value", ".a{fill:red !important blue}"),
        ("upper important", ".a{fill:red !IMPORTANT}"),
        ("nested parens", ".a{fill:f(g(1))}"),
        ("quote in function", ".a{fill:f(\"x\")}"),
        ("quote with paren in url", ".a{fill:url(\"a)\")}"),
        ("unclosed url string", ".a{fill:url(\"#g)}"),
        ("two strings in url", ".a{fill:url(\"#g\" \"x\")}"),
        ("semicolon in function", ".a{fill:f(;)}"),
        ("brace in function", ".a{a:f(}#i{b:c);fill:red}"),
        ("unclosed function", ".a{fill:f(1}"),
        ("stray paren", ".a{fill:red)}"),
        ("comment in function", ".a{fill:f(/**/)}"),
        ("brace in value comment", ".a{fill:% /* } */ }"),
        ("brace in gap comment", "rect:last-child /* { */ {fill:red}"),
        ("comment inside selector", ".a /**/ .b{fill:red}"),
        ("escape", ".\\31 a{fill:red}"),
        ("charset", "@charset \"UTF-8\"; .a{fill:red}"),
        ("functional pseudo", "rect:nth-child(2){fill:red}"),
        ("tilde", ".a ~ .b{fill:red}"),
        ("attribute tilde", "[class~=a]{fill:red}"),
        ("cdo", "&lt;!-- .a{fill:red} --&gt;"),
        ("non-ascii selector", ".\u{1b0}u{fill:red}"),
        ("ie hack name", ".a{*zoom:1;fill:red}"),
    ] {
        let start = Instant::now();
        let r = prepare(css_deep(sheet, 3).as_bytes(), &Options::default(), &lim());
        assert_eq!(r.err(), Some(ForgeError::Corrupt(STYLE_TOO)), "{name}");
        assert!(start.elapsed() < Duration::from_secs(2), "{name}");
    }
}

/// Real-world sheets that must keep rendering (Vietnamese and CJK exports included).
#[test]
fn svg_css_real_world_sheets_still_render() {
    let img = svg_renders(
        "illustrator.svg",
        include_str!("data/illustrator.svg").to_string(),
        Options::default(),
    );
    assert_eq!(img.get_pixel(400, 600).0, [0x1d, 0x1d, 0x1b, 255]);
    let inkscape = include_str!("data/inkscape.svg");
    assert!(inkscape.contains("@media print"));
    svg_renders("inkscape.svg", inkscape.to_string(), Options::default());
    svg_renders(
        "figma.svg",
        include_str!("data/figma.svg").to_string(),
        Options::default(),
    );
    let small = Options {
        svg_width: Some(200),
        ..Options::default()
    };
    // Affinity-style: 400 class rules of one declaration, 5000 elements
    let mut sheet = String::new();
    for i in 0..400 {
        sheet.push_str(&format!(".st{i}{{fill:#{:06X};}}", i * 1234 % 0xFF_FFFF));
    }
    let mut body = String::new();
    for i in 0..5000 {
        body.push_str(&format!(
            "<rect class=\"st{}\" x=\"{}\" y=\"{}\" width=\"1\" height=\"2\"/>",
            i % 400,
            i % 100,
            (i / 100) * 2
        ));
    }
    svg_renders(
        "affinity",
        format!("{SVG_H}<style>{sheet}</style>{body}</svg>"),
        small.clone(),
    );
    const R: &str = "<rect class=\"a\" width=\"50\" height=\"100\"/><rect class=\"b\" x=\"50\" width=\"50\" height=\"100\"/><text class=\"t\" x=\"5\" y=\"90\">Hi</text>";
    let grad = "<linearGradient id=\"g\"><stop offset=\"0\" stop-color=\"#00ff00\"/><stop offset=\"1\" stop-color=\"#00ff00\"/></linearGradient>";
    let b64: String = {
        let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut seed = 0x2545_F491u32;
        (0..200_000)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                alphabet[seed as usize % 64] as char
            })
            .collect()
    };
    let cases: Vec<(&str, String, Option<[u8; 4]>)> = vec![
        (
            "sketch",
            "<defs><style>.a { fill: #D8D8D8; stroke: #979797; } .b{fill-rule:evenodd}</style></defs>".into(),
            Some([0xD8, 0xD8, 0xD8, 255]),
        ),
        (
            "xd",
            "<defs><style>.a{fill:#fff;}.b{fill:none;stroke:#707070;stroke-width:2px;}.t{font-size:12px;font-family:SegoeUI, Segoe UI;}</style></defs>".into(),
            Some([255, 255, 255, 255]),
        ),
        (
            "svgo",
            "<style>.a{fill:red}.b{fill:#00f;opacity:.5}</style>".into(),
            Some([255, 0, 0, 255]),
        ),
        (
            "open sans",
            "<style>.t{font-family:'Open Sans', sans-serif;font-weight:700}.a{fill:red}</style>".into(),
            Some([255, 0, 0, 255]),
        ),
        (
            "font shorthand",
            "<style>.t{font:italic bold 12px/30px Georgia, serif}.a{fill:red}</style>".into(),
            Some([255, 0, 0, 255]),
        ),
        (
            "rgba and hsl",
            "<style>.a{fill:rgba(255,0,0,1);stroke:hsl(120,50%,50%)}</style>".into(),
            Some([255, 0, 0, 255]),
        ),
        (
            "important",
            "<style>.a{fill:red !important}.a{fill:blue}</style>".into(),
            Some([255, 0, 0, 255]),
        ),
        (
            "font-face with a 200 KB data uri",
            format!("<style>@font-face{{font-family:\"X\";src:url(data:font/woff2;base64,{b64}) format(\"woff2\")}}.t{{font-family:X}}.a{{fill:red}}</style>"),
            Some([255, 0, 0, 255]),
        ),
        (
            "vietnamese comments and font",
            "<style>/* M\u{e0}u ch\u{1ee7} \u{111}\u{1ea1}o \u{2013} ti\u{ea}u \u{111}\u{1ec1} */\n.t{font-family:'Be Vietnam Pro', Roboto; font-size:14px}\n.a{fill:#ff0000 /* \u{111}\u{1ecf} */}</style>".into(),
            Some([255, 0, 0, 255]),
        ),
        (
            "cjk font name",
            "<style>.t{font-family:\"\u{5fae}\u{8f6f}\u{96c5}\u{9ed1}\", \u{5b8b}\u{4f53}}.a{fill:red}</style>".into(),
            Some([255, 0, 0, 255]),
        ),
        (
            "comments between selector and brace",
            "<style>.a /* x */ {fill:red} .b/*y*/, /* z */ .c {fill:blue}</style>".into(),
            Some([255, 0, 0, 255]),
        ),
        (
            "fill url",
            format!("<defs>{grad}<style>.a{{fill:url(#g)}}</style></defs>"),
            Some([0, 255, 0, 255]),
        ),
        (
            "fill quoted url",
            format!("<defs>{grad}<style>.a{{fill:url(\"#g\")}} .b{{fill:url( '#g' )}}</style></defs>"),
            Some([0, 255, 0, 255]),
        ),
        (
            "media dark",
            "<style>.a{fill:red}@media (prefers-color-scheme: dark){.a{fill:blue}}</style>".into(),
            Some([255, 0, 0, 255]),
        ),
    ];
    for (name, style, expect) in cases {
        let src = format!("{SVG_H}{style}{R}</svg>");
        let img = svg_renders(name, src, small.clone());
        if let Some(px) = expect {
            assert_eq!(img.get_pixel(20, 100).0, px, "{name}");
        }
    }
}

// ---- fix round 5: `<use>` copies and attribute memory ----

/// usvg parses the linked subtree again for every `<use>` and applies the style sheet to
/// every copy, so the caps count parsed instances, not XML elements.
#[test]
fn svg_css_counts_use_copies() {
    for (name, src) in fixtures::use_amplification_reproducers() {
        let mut best = Duration::MAX;
        for _ in 0..3 {
            let (r, took) = on_small_stack(src.clone().into_bytes());
            assert_eq!(r.err(), Some(ForgeError::Corrupt(STYLE_TOO)), "{name}");
            best = best.min(took);
        }
        // other tests render in parallel here; the 50 ms bound is asserted in
        // pipeline_alloc.rs, whose tests run one at a time
        assert!(best < Duration::from_millis(250), "{name}: {best:?}");
    }
    // copies of a deep element backtrack through its XML ancestors: 2 selectors with 3
    // descendant combinators are fine on a 120-deep chain, not with 900 copies of its leaf
    let deep = |uses: usize| {
        format!(
            "{SVG_H}<style>{}</style>{}<rect id=\"r\" width=\"1\" height=\"1\"/>{}{}</svg>",
            "nope * * *{fill:red}".repeat(2),
            "<g>".repeat(120),
            "</g>".repeat(120),
            "<use xlink:href=\"#r\"/>".repeat(uses)
        )
    };
    svg_renders("deep, no copies", deep(0), Options::default());
    svg_fast_err("deep, 900 copies", deep(900), Options::default(), STYLE_TOO);
    // control: an ordinary sheet with a symbol used 20 times
    let ok = format!(
        "{SVG_H}<style>.a{{fill:#00ff00}} .b{{stroke:none}}</style><defs><g id=\"s\"><rect class=\"a b\" width=\"5\" height=\"5\"/></g></defs>{}</svg>",
        (0..20)
            .map(|i| format!("<use xlink:href=\"#s\" x=\"{}\"/>", i * 5))
            .collect::<String>()
    );
    let img = svg_renders("symbol x20", ok, Options::default());
    assert_eq!(img.get_pixel(20, 20).0, [0, 255, 0, 255]);
}

/// The declaration-application cap follows from a memory budget (about 85 bytes per
/// attribute usvg keeps): 55 distinct properties on 181k elements are refused, the same
/// sheet on 36k elements still renders.
#[test]
fn svg_css_attribute_memory_is_bounded() {
    svg_fast_err(
        "distinct_attrs 55 x 181768",
        fixtures::distinct_attrs_svg(55, 181_768),
        Options::default(),
        STYLE_TOO,
    );
    svg_fast_err(
        "font x 190k",
        format!(
            "{SVG_H}<style>*{{font:1px a}}</style>{}</svg>",
            "<g/>".repeat(190_000)
        ),
        Options::default(),
        STYLE_TOO,
    );
    svg_renders(
        "distinct_attrs 55 x 36000",
        fixtures::distinct_attrs_svg(55, 36_000),
        Options {
            svg_width: Some(64),
            ..Options::default()
        },
    );
}

/// `<use>` copies of attributes and `style` attributes share the attribute memory budget,
/// and simplecss's quadratic error positions are bounded (sheets and `style` attributes).
#[test]
fn svg_attribute_copies_and_error_positions_are_bounded() {
    for (name, src, msg) in fixtures::attribute_and_position_reproducers() {
        svg_fast_err(name, src, Options::default(), msg);
    }
    // controls: a few hundred numbers and an ordinary inline style still render
    let ok = format!(
        "{SVG_H}<style>.a{{stroke-dasharray:{}}}</style><rect class=\"a\" width=\"10\" height=\"10\" style=\"fill:#1d1d1b;stroke:#000;stroke-width:0.5\"/></svg>",
        "1 ".repeat(300)
    );
    let img = svg_renders("numbers control", ok, Options::default());
    assert_eq!(img.get_pixel(50, 50).0, [0x1d, 0x1d, 0x1b, 255]);
}

// ---- round 6: href parsing, text, value bytes and path data per instance ----

#[test]
fn svg_round6_reproducers_are_refused_fast() {
    for (name, src, msg) in fixtures::round6_reproducers() {
        let mut best = Duration::MAX;
        for _ in 0..3 {
            let (r, took) = on_small_stack(src.clone().into_bytes());
            assert_eq!(r.err(), Some(ForgeError::Corrupt(msg)), "{name}");
            best = best.min(took);
        }
        // other tests render in parallel here; the 50 ms bound is asserted in
        // pipeline_alloc.rs, whose tests run one at a time
        assert!(best < Duration::from_millis(250), "{name}: {best:?}");
    }
}

/// Ordinary documents that use the same features still render.
#[test]
fn svg_round6_controls_render() {
    svg_renders("sprite", fixtures::icon_sprite(true), Options::default());
    svg_renders(
        "sprite, no style",
        fixtures::icon_sprite(false),
        Options::default(),
    );
    // hrefs with surrounding spaces, quoted and unquoted url(), a normal tref
    let ok = format!(
        "{SVG_H}<defs><rect id=\"r\" width=\"50\" height=\"50\" fill=\"#00ff00\"/><linearGradient id=\"g\"><stop stop-color=\"#0000ff\"/></linearGradient><text id=\"t\">Xin ch\u{e0}o</text></defs><use href=\" #r \"/><rect x=\"50\" width=\"50\" height=\"50\" fill=\"url( '#g' )\"/><rect y=\"50\" width=\"50\" height=\"50\" style=\"fill:url(#g)\"/><text><tref xlink:href=\"#t\"/></text></svg>"
    );
    let img = svg_renders("hrefs", ok, Options::default());
    assert_eq!(img.get_pixel(100, 100).0, [0, 255, 0, 255]);
    assert_eq!(img.get_pixel(900, 100).0, [0, 0, 255, 255]);
    assert_eq!(img.get_pixel(100, 900).0, [0, 0, 255, 255]);
    // `href="#a b"` links to nothing in usvg: nothing is drawn, nothing is refused
    let none = format!(
        "{SVG_H}<defs><rect id=\"a b\" width=\"100\" height=\"100\" fill=\"red\"/><rect id=\"a\" width=\"100\" height=\"100\" fill=\"red\"/></defs><use href=\"#a b\"/></svg>"
    );
    let img = svg_renders("href with a space", none, Options::default());
    assert_eq!(img.get_pixel(500, 500).0[3], 0);
    // a long font-family list and a text label
    let fonts = format!(
        "{SVG_H}<style>.t{{font-family:'Be Vietnam Pro', 'Segoe UI', Roboto, 'Helvetica Neue', Arial, 'Noto Sans', sans-serif, 'Apple Color Emoji'}} .a{{fill:#00ff00}}</style><rect class=\"a\" width=\"100\" height=\"100\"/>{}</svg>",
        "<text class=\"t\" x=\"1\" y=\"5\">Nh\u{e3}n</text>".repeat(200)
    );
    let img = svg_renders("font list", fonts, Options::default());
    assert_eq!(img.get_pixel(500, 500).0, [0, 255, 0, 255]);
}

// ---- close-out: id maps, namespaced links, `url (...)`, text outside `<text>` ----

#[test]
fn svg_closeout_reproducers_are_refused_in_the_pre_pass() {
    for (name, src) in fixtures::closeout_reproducers() {
        let mut best = Duration::MAX;
        for _ in 0..3 {
            let (r, took) = on_small_stack(src.clone().into_bytes());
            assert_eq!(
                r.err(),
                Some(ForgeError::Corrupt("svg too complex")),
                "{name}"
            );
            best = best.min(took);
        }
        // the 50 ms bound is asserted in pipeline_alloc.rs (tests run one at a time)
        assert!(best < Duration::from_millis(250), "{name}: {best:?}");
    }
}

#[test]
fn svg_closeout_controls_render() {
    let small = Options {
        svg_width: Some(256),
        ..Options::default()
    };
    // 1000-symbol icon set, 100 of them used
    let sym: String = (0..1000)
        .map(|i| format!("<symbol id=\"i{i}\" viewBox=\"0 0 24 24\"><path d=\"M{} 2l10 10-10 10z\"/><path d=\"M2 2h20v2H2z\"/></symbol>", i % 20))
        .collect();
    let uses: String = (0..1000)
        .step_by(10)
        .map(|i| {
            format!(
                "<use xlink:href=\"#i{i}\" x=\"{}\" y=\"{}\" width=\"24\" height=\"24\"/>",
                i % 40 * 25,
                i / 40 * 25
            )
        })
        .collect();
    svg_renders(
        "1000 symbols",
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" viewBox=\"0 0 1000 1000\"><defs>{sym}</defs>{uses}</svg>"
        ),
        small.clone(),
    );
    // a chart with 500 text labels (Vietnamese)
    let labels: String = (0..500)
        .map(|i| format!("<text x=\"{}\" y=\"{}\" font-family=\"Arial, sans-serif\" font-size=\"10\">Nh\u{e3}n {i}: Gi\u{e1} tr\u{1ecb} {}.5</text>", i % 20 * 50, i / 20 * 40, i * 3))
        .collect();
    let bars: String = (0..500)
        .map(|i| {
            format!(
                "<rect x=\"{}\" y=\"{}\" width=\"40\" height=\"{}\" fill=\"#4a90d9\"/>",
                i % 20 * 50,
                1000 - i % 37 * 20,
                i % 37 * 20
            )
        })
        .collect();
    svg_renders(
        "chart with 500 labels",
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 1000 1000\"><style>text{{font-weight:bold}}</style>{bars}{labels}</svg>"
        ),
        small.clone(),
    );
    // Inkscape text with xml:space="preserve", reused once; xlink:href on a gradient
    let lines: String = (0..200)
        .map(|i| format!("\n      <tspan sodipodi:role=\"line\" x=\"10\" y=\"{}\" id=\"tspan{i}\" style=\"font-size:8px\">Line {i} of the description</tspan>", i * 10))
        .collect();
    let ink = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" xmlns:sodipodi=\"http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd\" viewBox=\"0 0 100 100\">\n  <defs><linearGradient id=\"a\"><stop stop-color=\"#00ff00\"/></linearGradient><linearGradient id=\"b\" xlink:href=\"#a\"/></defs>\n  <rect width=\"100\" height=\"100\" fill=\"url(#b)\"/>\n  <g id=\"layer1\">\n    <text xml:space=\"preserve\" id=\"t1\" style=\"font-size:8px\">{lines}\n    </text>\n  </g>\n  <use xlink:href=\"#t1\" x=\"50\"/>\n</svg>"
    );
    let img = svg_renders("inkscape text reuse", ink, small.clone());
    assert_eq!(img.get_pixel(128, 128).0, [0, 255, 0, 255]);
    // pretty-printed group reused 600 times
    svg_renders("pretty group x 600", fixtures::pretty_group_use(), small);
}
