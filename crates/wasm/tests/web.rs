//! wasm-bindgen tests for the JS boundary. They only use bytes, so they run under Node
//! (`wasm-pack test --node crates/wasm`) as well as in a browser.
#![cfg(target_arch = "wasm32")]
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "../../core/tests/fixtures.rs"]
mod fixtures;

use image_forge_wasm::{self as api, formats};
use js_sys::{Array, Reflect, Uint8Array};
use wasm_bindgen::{JsCast, JsError, JsValue};
use wasm_bindgen_test::{console_log, wasm_bindgen_test};

/// Byte input as JS passes it: a `Uint8Array` in the JS heap, copied in by the binding.
fn u8a(bytes: &[u8]) -> JsValue {
    Uint8Array::from(bytes).into()
}

fn convert(bytes: &[u8], options: JsValue) -> Result<Vec<u8>, JsError> {
    api::convert(&u8a(bytes), &options)
}

fn prepare(bytes: &[u8], options: JsValue) -> Result<JsValue, JsError> {
    api::prepare(&u8a(bytes), &options)
}

fn probe(bytes: &[u8]) -> Result<JsValue, JsError> {
    api::probe(&u8a(bytes))
}

fn convert_rgba(rgba: &Uint8Array, w: u32, h: u32, options: JsValue) -> Result<Vec<u8>, JsError> {
    api::convert_rgba(rgba.as_ref(), &w.into(), &h.into(), &options)
}

fn prepare_rgba(rgba: &Uint8Array, w: u32, h: u32, options: JsValue) -> Result<JsValue, JsError> {
    api::prepare_rgba(rgba.as_ref(), &w.into(), &h.into(), &options)
}

fn opts(json: &str) -> JsValue {
    js_sys::JSON::parse(json).unwrap()
}

/// The thrown value must be a real JS `Error`; returns its `message`.
fn message(e: JsError) -> String {
    let v: JsValue = e.into();
    let err: js_sys::Error = v.dyn_into().expect("a JS Error");
    String::from(err.message())
}

fn get(obj: &JsValue, key: &str) -> JsValue {
    Reflect::get(obj, &JsValue::from_str(key)).unwrap()
}

fn rgba_of(w: u32, h: u32) -> Uint8Array {
    Uint8Array::from(fixtures::gradient(w, h).as_raw().as_slice())
}

#[wasm_bindgen_test]
fn convert_png_to_jpeg_in_wasm() {
    let src = fixtures::png(8, 6, [10, 200, 30, 255]);
    let out = convert(&src, opts(r#"{"target":"jpeg","quality":70}"#)).unwrap();
    assert_eq!(&out[..3], &[0xFF, 0xD8, 0xFF]);
}

#[wasm_bindgen_test]
fn error_message_is_code() {
    let e = convert(b"hello", opts(r#"{"target":"png"}"#)).unwrap_err();
    assert_eq!(message(e), "unknown_format");
    let e = probe(b"hello").unwrap_err();
    assert_eq!(message(e), "unknown_format");
    let e = prepare(b"hello", opts(r#"{"target":"png"}"#)).unwrap_err();
    assert_eq!(message(e), "unknown_format");
    // Truncated JPEG: corrupt, never a trap.
    let mut jpeg = fixtures::jpeg(32, 32, 80);
    jpeg.truncate(jpeg.len() / 2);
    let e = convert(&jpeg, opts(r#"{"target":"png"}"#)).unwrap_err();
    assert_eq!(message(e), "corrupt");
}

#[wasm_bindgen_test]
fn formats_lists_jpeg_writable() {
    let list: Array = formats().dyn_into().unwrap();
    assert_eq!(list.length(), 12);
    let find = |name: &str| {
        list.iter()
            .find(|f| get(f, "name").as_string().as_deref() == Some(name))
            .unwrap()
    };
    let jpeg = find("jpeg");
    assert_eq!(get(&jpeg, "mime").as_string().unwrap(), "image/jpeg");
    assert_eq!(get(&jpeg, "extension").as_string().unwrap(), "jpg");
    assert_eq!(get(&jpeg, "read").as_bool(), Some(true));
    assert_eq!(get(&jpeg, "write").as_bool(), Some(true));
    let avif = find("avif");
    assert_eq!(get(&avif, "read").as_bool(), Some(false));
    // the main package has no AVIF encoder (the `image-forge-avif` package does)
    assert_eq!(get(&avif, "write").as_bool(), Some(false));
    let svg = find("svg");
    assert_eq!(get(&svg, "read").as_bool(), Some(true));
    assert_eq!(get(&svg, "write").as_bool(), Some(false));
    // A plain object, not a Map.
    assert!(jpeg.is_object() && !jpeg.is_instance_of::<js_sys::Map>());
}

#[wasm_bindgen_test]
fn bad_options_message_is_fixed() {
    let src = fixtures::png(2, 2, [1, 2, 3, 255]);
    let cases = [
        r#"{"target":"png","quality":"SECRET_MARKER_123"}"#,
        r#"{"target":"SECRET_MARKER_123"}"#,
        r#"{"target":42}"#,
        r#"{"target":"png","maxWidth":"SECRET_MARKER_123"}"#,
        r#"{"target":"png","maxWidth":-1}"#,
        r#"{"target":"png","quality":300}"#,
        r#"{"target":"png","quality":80.5}"#,
        r#"{"target":"png","background":[1,2]}"#,
        r#"{"target":"png","background":"SECRET_MARKER_123"}"#,
        r#"{"target":"png","svgWidth":{"SECRET_MARKER_123":1}}"#,
        r#""SECRET_MARKER_123""#,
        r#"null"#,
        r#"[1,2,3]"#,
    ];
    for case in cases {
        for e in [
            convert(&src, opts(case)).expect_err(case),
            prepare(&src, opts(case)).expect_err(case),
            convert_rgba(&rgba_of(2, 2), 2, 2, opts(case)).expect_err(case),
        ] {
            let m = message(e);
            assert_eq!(m, "bad_options", "{case}");
            assert!(!m.contains("SECRET_MARKER_123"));
        }
    }
    let e = convert(&src, JsValue::UNDEFINED).unwrap_err();
    assert_eq!(message(e), "bad_options");
}

#[wasm_bindgen_test]
fn probe_reports_animated_gif() {
    let p = probe(&fixtures::gif(5, 4, 3)).unwrap();
    assert_eq!(get(&p, "format").as_string().unwrap(), "gif");
    assert_eq!(get(&p, "width").as_f64(), Some(5.0));
    assert_eq!(get(&p, "height").as_f64(), Some(4.0));
    assert_eq!(get(&p, "animated").as_bool(), Some(true));
    let p = probe(&fixtures::png(3, 2, [0, 0, 0, 255])).unwrap();
    assert_eq!(get(&p, "format").as_string().unwrap(), "png");
    assert_eq!(get(&p, "animated").as_bool(), Some(false));
}

#[wasm_bindgen_test]
fn prepare_returns_rgba_of_expected_length() {
    let src = fixtures::png(7, 5, [9, 8, 7, 255]);
    let p = prepare(&src, opts(r#"{"target":"webp"}"#)).unwrap();
    assert_eq!(get(&p, "width").as_f64(), Some(7.0));
    assert_eq!(get(&p, "height").as_f64(), Some(5.0));
    let rgba: Uint8Array = get(&p, "rgba").dyn_into().expect("rgba is a Uint8Array");
    assert_eq!(rgba.length(), 7 * 5 * 4);
    assert_eq!(rgba.to_vec()[..4], [9, 8, 7, 255]);
    // The resize box applies.
    let p = prepare(&src, opts(r#"{"target":"webp","maxWidth":3}"#)).unwrap();
    let (w, h) = (
        get(&p, "width").as_f64().unwrap(),
        get(&p, "height").as_f64().unwrap(),
    );
    let rgba: Uint8Array = get(&p, "rgba").dyn_into().unwrap();
    assert_eq!(w, 3.0);
    assert_eq!(f64::from(rgba.length()), w * h * 4.0);
}

#[wasm_bindgen_test]
fn convert_rgba_rejects_wrong_length() {
    let o = || opts(r#"{"target":"png"}"#);
    let short = Uint8Array::new_with_length(4 * 4 * 4 - 1);
    assert_eq!(
        message(convert_rgba(&short, 4, 4, o()).unwrap_err()),
        "corrupt"
    );
    let long = Uint8Array::new_with_length(4 * 4 * 4 + 1);
    assert_eq!(
        message(convert_rgba(&long, 4, 4, o()).unwrap_err()),
        "corrupt"
    );
    let empty = Uint8Array::new_with_length(0);
    assert_eq!(
        message(convert_rgba(&empty, 0, 0, o()).unwrap_err()),
        "corrupt"
    );
    assert_eq!(
        message(convert_rgba(&empty, 0, 5, o()).unwrap_err()),
        "corrupt"
    );
    // The right length converts.
    let out = convert_rgba(&rgba_of(4, 4), 4, 4, o()).unwrap();
    assert_eq!(&out[..8], b"\x89PNG\r\n\x1a\n");
}

#[wasm_bindgen_test]
fn convert_rgba_rejects_too_many_pixels() {
    let o = || opts(r#"{"target":"png"}"#);
    let tiny = Uint8Array::new_with_length(16);
    for (w, h) in [
        (100_000, 100_000),
        (u32::MAX, u32::MAX),
        (50_000_001, 1),
        (u32::MAX, 1),
    ] {
        let e = convert_rgba(&tiny, w, h, o()).unwrap_err();
        assert_eq!(message(e), "too_many_pixels", "{w}x{h}");
    }
}

#[wasm_bindgen_test]
fn avif_output_lives_in_its_own_package() {
    // This package is built without the encoder (the `image-forge-avif` package has it).
    let src = fixtures::png_of(&fixtures::gradient(64, 64));
    let e = convert(&src, opts(r#"{"target":"avif","quality":60}"#)).unwrap_err();
    assert_eq!(message(e), "unsupported");
    let e = convert_rgba(&rgba_of(64, 64), 64, 64, opts(r#"{"target":"avif"}"#)).unwrap_err();
    assert_eq!(message(e), "unsupported");
}

#[wasm_bindgen_test]
fn prepare_rgba_applies_the_resize_box() {
    let p = prepare_rgba(
        &rgba_of(64, 32),
        64,
        32,
        opts(r#"{"target":"avif","maxWidth":16}"#),
    )
    .unwrap();
    assert_eq!(get(&p, "width").as_f64(), Some(16.0));
    assert_eq!(get(&p, "height").as_f64(), Some(8.0));
    let rgba: Uint8Array = get(&p, "rgba").unchecked_into();
    assert_eq!(rgba.length(), 16 * 8 * 4);
    // same validation as convertRgba: a wrong buffer length is refused before anything is copied
    let e = prepare_rgba(
        &Uint8Array::new_with_length(10),
        64,
        32,
        opts(r#"{"target":"avif"}"#),
    )
    .unwrap_err();
    assert_eq!(message(e), "corrupt");
}

#[wasm_bindgen_test]
fn svg_input_converts_in_wasm() {
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" viewBox="0 0 10 10"><rect width="10" height="10" fill="#ff0000"/></svg>"##;
    let p = probe(svg).unwrap();
    assert_eq!(get(&p, "format").as_string().unwrap(), "svg");
    let o = || opts(r#"{"target":"png","svgWidth":32}"#);
    let prepared = prepare(svg, o()).unwrap();
    assert_eq!(get(&prepared, "width").as_f64(), Some(32.0));
    assert_eq!(get(&prepared, "height").as_f64(), Some(32.0));
    let rgba: Uint8Array = get(&prepared, "rgba").dyn_into().unwrap();
    assert_eq!(rgba.to_vec()[..4], [255, 0, 0, 255]);
    let out = convert(svg, o()).unwrap();
    assert_eq!(&out[..8], b"\x89PNG\r\n\x1a\n");
}

#[wasm_bindgen_test]
fn bomb_header_is_refused_in_wasm() {
    let bomb = fixtures::png_with_header_dims(100_000, 100_000);
    assert_eq!(message(probe(&bomb).unwrap_err()), "too_many_pixels");
    let e = convert(&bomb, opts(r#"{"target":"jpeg"}"#)).unwrap_err();
    assert_eq!(message(e), "too_many_pixels");
    let e = prepare(&bomb, opts(r#"{"target":"webp"}"#)).unwrap_err();
    assert_eq!(message(e), "too_many_pixels");
}

#[wasm_bindgen_test]
fn iccp_png_converts_in_wasm() {
    let profile = fixtures::icc_profile(fixtures::P3_D50, 2.2);
    let src = fixtures::png_with_iccp(2, 2, [200, 100, 50], &profile);
    let p = prepare(&src, opts(r#"{"target":"png"}"#)).unwrap();
    let rgba: Uint8Array = get(&p, "rgba").dyn_into().unwrap();
    let px = rgba.to_vec();
    assert!(
        px[0] >= 210 && px[2] <= 40 && px[3] == 255,
        "{:?}",
        &px[..4]
    );
    let out = convert(&src, opts(r#"{"target":"jpeg"}"#)).unwrap();
    assert_eq!(&out[..3], &[0xFF, 0xD8, 0xFF]);
}

#[wasm_bindgen_test]
fn unsupported_write_target_message() {
    let src = fixtures::png(2, 2, [1, 2, 3, 255]);
    let e = convert(&src, opts(r#"{"target":"svg"}"#)).unwrap_err();
    assert_eq!(message(e), "unsupported");
    let e = convert_rgba(&rgba_of(2, 2), 2, 2, opts(r#"{"target":"svg"}"#)).unwrap_err();
    assert_eq!(message(e), "unsupported");
    // AVIF is not decoded by core: the browser must decode it.
    let e = convert(&fixtures::avif_with_ispe(4, 4), opts(r#"{"target":"png"}"#)).unwrap_err();
    assert_eq!(message(e), "unsupported");
}

#[wasm_bindgen_test]
fn oversized_input_is_too_large() {
    let big = vec![0u8; 52_428_801];
    assert_eq!(message(probe(&big).unwrap_err()), "too_large");
    let e = convert(&big, opts(r#"{"target":"png"}"#)).unwrap_err();
    assert_eq!(message(e), "too_large");
}

/// The module's linear memory has a hard maximum of 2 GiB (32768 pages), set at link time
/// by `crates/wasm/build.rs`. Neither check below commits any memory: both requests are
/// refused up front because they exceed the maximum.
#[wasm_bindgen_test]
fn memory_maximum_is_2_gib() {
    const PAGE: f64 = 65_536.0;
    const MAX_PAGES: f64 = 32_768.0;
    let memory = wasm_bindgen::memory();
    let buffer = get(&memory, "buffer");
    let pages = get(&buffer, "byteLength").as_f64().unwrap() / PAGE;
    assert!(pages < MAX_PAGES, "{pages} pages already");
    // JS side: growing one page past the maximum throws a RangeError.
    let grow: js_sys::Function = get(&memory, "grow").dyn_into().unwrap();
    let past = Array::of1(&JsValue::from_f64(MAX_PAGES - pages + 1.0));
    let err = Reflect::apply(&grow, &memory, &past).expect_err("grow past 2 GiB must throw");
    assert!(err.is_instance_of::<js_sys::RangeError>(), "{err:?}");
    // Rust side: the allocator's memory.grow returns -1, so a fallible reservation over
    // 2 GiB fails (an infallible one would abort: RuntimeError "unreachable").
    // `black_box` keeps LLVM from eliding the allocation (and assuming it succeeded).
    use std::hint::black_box;
    let mut v: Vec<u8> = Vec::new();
    let over = v.try_reserve_exact(black_box((1 << 31) + 1));
    black_box(&v);
    assert!(over.is_err());
    // Ordinary allocations still work.
    let ok = v.try_reserve_exact(black_box(16 << 20));
    black_box(&v);
    assert!(ok.is_ok());
}

/// The largest legitimate input: a 7071x7071 (49,999,041 px) high-entropy JPEG (q30,
/// about 28 MB) converts to PNG without trapping. Decode (RGB + RGBA) plus a PNG of noise
/// needs more than 1 GiB of linear memory, hence the 2 GiB maximum.
///
/// Release only (debug wasm is far too slow): `wasm-pack test --node --release crates/wasm`.
#[wasm_bindgen_test]
#[cfg_attr(debug_assertions, ignore)]
fn max_size_noise_jpeg_converts_to_png() {
    use image::ImageEncoder;
    use image::codecs::jpeg::JpegEncoder;
    const SIDE: u32 = 7071;
    let t0 = js_sys::Date::now();
    let jpeg = {
        let mut rgb = vec![0u8; (SIDE * SIDE * 3) as usize];
        let mut s: u32 = 12345;
        for b in &mut rgb {
            s = s.wrapping_mul(1_103_515_245).wrapping_add(12345);
            *b = (s >> 24) as u8;
        }
        let mut out = Vec::new();
        JpegEncoder::new_with_quality(&mut out, 30)
            .write_image(&rgb, SIDE, SIDE, image::ExtendedColorType::Rgb8)
            .unwrap();
        u8a(&out) // generation buffers are freed here; only the JS copy is kept
    };
    let len = jpeg.unchecked_ref::<Uint8Array>().length();
    assert!(len < 52_428_800, "{len}");
    let t1 = js_sys::Date::now();
    let png = api::convert(&jpeg, &opts(r#"{"target":"png"}"#)).unwrap();
    let t2 = js_sys::Date::now();
    let pages = get(&get(&wasm_bindgen::memory(), "buffer"), "byteLength")
        .as_f64()
        .unwrap()
        / 65_536.0;
    console_log!(
        "50 MP noise jpeg {} bytes (generated in {} ms) -> png {} bytes in {} ms; memory {} pages",
        len,
        t1 - t0,
        png.len(),
        t2 - t1,
        pages
    );
    assert_eq!(&png[..4], &[0x89, b'P', b'N', b'G']);
}

fn inspect(bytes: &[u8]) -> Result<JsValue, JsError> {
    api::inspect(&u8a(bytes))
}

fn strip_metadata(bytes: &[u8], keep_icc: bool) -> Result<Vec<u8>, JsError> {
    api::strip_metadata(&u8a(bytes), &keep_icc.into())
}

fn convert_to_target(bytes: &[u8], options: JsValue, target: f64) -> Result<JsValue, JsError> {
    api::convert_to_target(&u8a(bytes), &options, &target.into())
}

#[wasm_bindgen_test]
fn inspect_reports_what_the_file_declares() {
    let plain = inspect(&fixtures::jpeg(16, 16, 80)).unwrap();
    assert_eq!(get(&plain, "format").as_string().as_deref(), Some("jpeg"));
    assert_eq!(get(&plain, "hasExif").as_bool(), Some(false));
    assert_eq!(get(&get(&plain, "c2pa"), "present").as_bool(), Some(false));

    let rotated = inspect(&fixtures::jpeg_with_orientation(16, 16, 6)).unwrap();
    assert_eq!(get(&rotated, "hasExif").as_bool(), Some(true));
    assert_eq!(get(&rotated, "orientation").as_f64(), Some(6.0));

    let all = inspect(&fixtures::jpeg_with_all_metadata()).unwrap();
    assert_eq!(get(&all, "hasXmp").as_bool(), Some(true));
    assert_eq!(get(&all, "hasIcc").as_bool(), Some(true));
    let png = inspect(&fixtures::png_with_all_metadata()).unwrap();
    assert_eq!(get(&png, "format").as_string().as_deref(), Some("png"));
    assert_eq!(get(&png, "hasXmp").as_bool(), Some(true));
}

#[wasm_bindgen_test]
fn inspect_and_strip_errors_are_fixed_codes() {
    assert_eq!(message(inspect(b"hello").unwrap_err()), "unknown_format");
    assert_eq!(
        message(strip_metadata(b"hello", true).unwrap_err()),
        "unknown_format"
    );
    let mut jpeg = fixtures::jpeg_with_all_metadata();
    jpeg.truncate(30);
    assert_eq!(message(inspect(&jpeg).unwrap_err()), "corrupt");
    assert_eq!(message(strip_metadata(&jpeg, true).unwrap_err()), "corrupt");
    let e = api::strip_metadata(&u8a(&fixtures::jpeg(8, 8, 80)), &JsValue::from_str("yes"))
        .unwrap_err();
    assert_eq!(message(e), "bad_options");
}

#[wasm_bindgen_test]
fn strip_metadata_removes_xmp_keeps_the_picture_and_honours_the_icc_flag() {
    let src = fixtures::jpeg_with_all_metadata();
    let kept = strip_metadata(&src, true).unwrap();
    let info = inspect(&kept).unwrap();
    assert_eq!(get(&info, "hasXmp").as_bool(), Some(false));
    assert_eq!(get(&info, "hasIcc").as_bool(), Some(true));
    let dropped = strip_metadata(&src, false).unwrap();
    assert_eq!(
        get(&inspect(&dropped).unwrap(), "hasIcc").as_bool(),
        Some(false)
    );
    // still a decodable image of the same size
    let png = convert(&dropped, opts(r#"{"target":"png"}"#)).unwrap();
    assert_eq!(&png[..4], &[0x89, b'P', b'N', b'G']);
    assert!(dropped.len() < src.len());
}

#[wasm_bindgen_test]
fn dhash_rgba_is_sixteen_hex_digits_and_checks_its_input() {
    let h = api::dhash_rgba(rgba_of(32, 32).as_ref(), &32u32.into(), &32u32.into()).unwrap();
    assert_eq!(h.len(), 16);
    assert!(h.chars().all(|c| c.is_ascii_hexdigit()));
    let e = api::dhash_rgba(rgba_of(32, 32).as_ref(), &31u32.into(), &32u32.into()).unwrap_err();
    assert_eq!(message(e), "corrupt");
    let e = api::dhash_rgba(
        Uint8Array::new_with_length(0).as_ref(),
        &0u32.into(),
        &0u32.into(),
    )
    .unwrap_err();
    assert_eq!(message(e), "corrupt");
}

#[wasm_bindgen_test]
fn convert_to_target_finds_a_jpeg_quality_that_fits() {
    let src = fixtures::png_of(&fixtures::gradient(128, 128));
    let big = convert_to_target(&src, opts(r#"{"target":"jpeg"}"#), 100_000_000.0).unwrap();
    assert_eq!(get(&big, "reached").as_bool(), Some(true));
    assert_eq!(get(&big, "quality").as_f64(), Some(100.0));
    let full = get(&big, "bytes").unchecked_into::<Uint8Array>().length();
    let budget = f64::from(full / 2);
    let fit = convert_to_target(&src, opts(r#"{"target":"jpeg"}"#), budget).unwrap();
    assert_eq!(get(&fit, "reached").as_bool(), Some(true));
    assert!(f64::from(get(&fit, "bytes").unchecked_into::<Uint8Array>().length()) <= budget);
    let tiny = convert_to_target(&src, opts(r#"{"target":"jpeg"}"#), 10.0).unwrap();
    assert_eq!(get(&tiny, "reached").as_bool(), Some(false));
    assert_eq!(get(&tiny, "quality").as_f64(), Some(1.0));
}

#[wasm_bindgen_test]
fn convert_to_target_refuses_other_targets_and_bad_budgets() {
    let src = fixtures::png(8, 8, [1, 2, 3, 255]);
    assert_eq!(
        message(convert_to_target(&src, opts(r#"{"target":"png"}"#), 1000.0).unwrap_err()),
        "unsupported"
    );
    for bad in [0.0, -5.0, f64::NAN, f64::INFINITY, 1.5, 4_294_967_296.0] {
        assert_eq!(
            message(convert_to_target(&src, opts(r#"{"target":"jpeg"}"#), bad).unwrap_err()),
            "bad_options",
            "{bad}"
        );
    }
}

#[wasm_bindgen_test]
fn recipe_rotates_and_crops_in_wasm() {
    let src = fixtures::png_of(&fixtures::gradient(40, 20));
    let out = convert(
        &src,
        opts(r#"{"target":"png","recipe":{"v":1,"rotate":90}}"#),
    )
    .unwrap();
    let dec = image::load_from_memory(&out).unwrap();
    assert_eq!((dec.width(), dec.height()), (20, 40));
    let out = convert(&src, opts(r#"{"target":"png","recipe":{"crop":{"x":4,"y":2,"w":10,"h":6},"exposure":1,"curve":[[0,0],[0.5,0.7],[1,1]]}}"#)).unwrap();
    let dec = image::load_from_memory(&out).unwrap();
    assert_eq!((dec.width(), dec.height()), (10, 6));
    // null and absent recipes are plain conversions
    assert!(convert(&src, opts(r#"{"target":"png","recipe":null}"#)).is_ok());
}

#[wasm_bindgen_test]
fn hostile_recipes_are_bad_options() {
    let src = fixtures::png_of(&fixtures::gradient(8, 8));
    let many = format!("[{}]", ["[0.5,0.5]"; 17].join(","));
    for bad in [
        r#"{"target":"png","recipe":5}"#.to_string(),
        r#"{"target":"png","recipe":"x"}"#.to_string(),
        r#"{"target":"png","recipe":[]}"#.to_string(),
        r#"{"target":"png","recipe":{"exposure":"1"}}"#.to_string(),
        r#"{"target":"png","recipe":{"flipH":1}}"#.to_string(),
        r#"{"target":"png","recipe":{"crop":{"x":1,"y":1,"w":1}}}"#.to_string(),
        r#"{"target":"png","recipe":{"crop":{"x":-1,"y":1,"w":1,"h":1}}}"#.to_string(),
        r#"{"target":"png","recipe":{"crop":{"x":4294967296,"y":1,"w":1,"h":1}}}"#.to_string(),
        r#"{"target":"png","recipe":{"curve":{"0":[0,0],"length":1}}}"#.to_string(),
        r#"{"target":"png","recipe":{"curve":[[0,0,0]]}}"#.to_string(),
        r#"{"target":"png","recipe":{"curve":[["a",0]]}}"#.to_string(),
        format!(r#"{{"target":"png","recipe":{{"curve":{many}}}}}"#),
    ] {
        let e = convert(&src, opts(&bad)).unwrap_err();
        assert_eq!(message(e), "bad_options", "{bad}");
    }
}

#[wasm_bindgen_test]
fn wild_but_valid_recipe_values_are_clamped_not_rejected() {
    let src = fixtures::png_of(&fixtures::gradient(8, 8));
    // a counter-clockwise or fractional rotation is normalised (quarter turns only), not an error
    let out = convert(
        &src,
        opts(r#"{"target":"png","recipe":{"rotate":-90,"v":999}}"#),
    )
    .unwrap();
    let dec = image::load_from_memory(&out).unwrap();
    assert_eq!((dec.width(), dec.height()), (8, 8));
    let out = convert(&src, opts(r#"{"target":"png","recipe":{"rotate":90.5}}"#)).unwrap();
    assert_eq!(image::load_from_memory(&out).unwrap().width(), 8);
    let out = convert(&src, opts(r#"{"target":"png","recipe":{"exposure":1e30,"contrast":-1e9,"rotate":45,"crop":{"x":4294967295,"y":4294967295,"w":4294967295,"h":0}}}"#)).unwrap();
    let dec = image::load_from_memory(&out).unwrap();
    assert!(dec.width() >= 1 && dec.height() >= 1);
}

#[wasm_bindgen_test]
fn preview_applies_the_recipe_like_the_export_and_exposes_the_curve() {
    let px = rgba_of(8, 4);
    let p = api::apply_recipe_preview(
        px.as_ref(),
        &8u32.into(),
        &4u32.into(),
        &opts(r#"{"rotate":90,"exposure":1}"#),
    )
    .unwrap();
    assert_eq!(
        (get(&p, "width").as_f64(), get(&p, "height").as_f64()),
        (Some(4.0), Some(8.0))
    );
    // null recipe = identity
    let p =
        api::apply_recipe_preview(px.as_ref(), &8u32.into(), &4u32.into(), &JsValue::NULL).unwrap();
    let out: Uint8Array = get(&p, "rgba").unchecked_into();
    assert_eq!(out.to_vec(), px.to_vec());
    let lut = api::curve_lut(&opts(r#"{"curve":[[0,0],[0.25,0.5],[1,1]]}"#), &5u32.into()).unwrap();
    assert_eq!(lut.len(), 5);
    assert!(lut[1] > 0.25, "shadows lifted: {lut:?}");
    let e = api::curve_lut(&opts("5"), &5u32.into()).unwrap_err();
    assert_eq!(message(e), "bad_options");
}
