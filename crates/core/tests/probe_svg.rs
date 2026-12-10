#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "fixtures.rs"]
mod fixtures;

use std::time::{Duration, Instant};

use image_forge_core::{ForgeError, Format, Limits, Probe, probe};

fn lim() -> Limits {
    Limits::default()
}

fn on_small_stack(input: Vec<u8>) -> Result<Probe, ForgeError> {
    std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(move || probe(&input, &Limits::default()))
        .unwrap()
        .join()
        .unwrap()
}

fn size(r: Result<Probe, ForgeError>) -> (u32, u32) {
    let p = r.unwrap();
    assert_eq!(p.format, Format::Svg);
    (p.width, p.height)
}

#[test]
fn svg_use_bomb_probes_fast() {
    const K: usize = 90_000;
    let mut s = String::from(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20\" height=\"10\"><g id=\"big\">",
    );
    s.push_str(&"<x/>".repeat(K));
    s.push_str("</g>");
    s.push_str(&"<use href=\"#big\" x=\"0\"/>".repeat(K));
    s.push_str("</svg>");
    assert!(s.len() > 2_000_000);
    let start = Instant::now();
    let r = probe(s.as_bytes(), &lim());
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "{:?}",
        start.elapsed()
    );
    assert_eq!(size(r), (20, 10));
}

#[test]
fn svg_use_cycle_probes_fast_on_small_stack() {
    let cycle = br##"<svg xmlns="http://www.w3.org/2000/svg" width="5" height="6"><g id="a"><use href="#b"/></g><g id="b"><use href="#a"/></g></svg>"##;
    assert_eq!(size(on_small_stack(cycle.to_vec())), (5, 6));
    let mut chain =
        String::from("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"7\" height=\"8\">");
    for i in 0..600 {
        chain.push_str(&format!("<use id=\"u{i}\" href=\"#u{}\"/>", i + 1));
    }
    chain.push_str("</svg>");
    assert_eq!(size(on_small_stack(chain.into_bytes())), (7, 8));
}

#[test]
fn svg_deep_nesting_probes_on_small_stack() {
    let mut s =
        String::from("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\">");
    s.push_str(&"<g>".repeat(100_000));
    assert_eq!(size(on_small_stack(s.into_bytes())), (10, 10));
}

#[test]
fn svg_with_dtd_internal_subset_is_corrupt() {
    let s = br#"<?xml version="1.0"?><!DOCTYPE svg [<!ENTITY a "b">]><svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>"#;
    assert_eq!(
        probe(s, &lim()),
        Err(ForgeError::Corrupt("svg DTD not supported"))
    );
}

#[test]
fn svg_with_public_doctype_is_accepted() {
    let s = br#"<?xml version="1.0" encoding="utf-8"?>
<!-- Generator: Illustrator -->
<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd">
<svg version="1.1" xmlns="http://www.w3.org/2000/svg" width="64px" height="48px"></svg>"#;
    assert_eq!(size(probe(s, &lim())), (64, 48));
}

#[test]
fn svg_comment_before_root_with_fake_svg_tag() {
    let s = br#"<!-- <svg width="1" height="1"> --><svg xmlns="http://www.w3.org/2000/svg" width="30" height="40"/>"#;
    assert_eq!(size(probe(s, &lim())), (30, 40));
}

#[test]
fn svg_percent_size_uses_viewbox() {
    let s = br#"<svg xmlns="http://www.w3.org/2000/svg" width="100%" height="100%" viewBox="0 0 30 20"/>"#;
    assert_eq!(size(probe(s, &lim())), (30, 20));
}

#[test]
fn svg_units_convert_to_px() {
    for (w, h, expect) in [
        ("1in", "6pc", (96, 96)),
        ("72pt", "25.4mm", (96, 96)),
        ("2.54cm", "10", (96, 10)),
        ("2em", "2ex", (32, 16)),
        ("10.2px", "3", (11, 3)),
    ] {
        let s = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\"/>");
        assert_eq!(size(probe(s.as_bytes(), &lim())), expect, "{w} x {h}");
    }
}

#[test]
fn svg_missing_size_is_corrupt() {
    let s = br#"<svg xmlns="http://www.w3.org/2000/svg"><rect width="5" height="5"/></svg>"#;
    assert_eq!(
        probe(s, &lim()),
        Err(ForgeError::Corrupt("svg has no size"))
    );
}

#[test]
fn svg_root_tag_too_large_is_corrupt() {
    let mut s = String::from("<svg xmlns=\"http://www.w3.org/2000/svg\" data-x=\"");
    s.push_str(&"a".repeat(70_000));
    s.push_str("\" width=\"1\" height=\"1\"/>");
    assert_eq!(
        probe(s.as_bytes(), &lim()),
        Err(ForgeError::Corrupt("svg root tag too large"))
    );
}

#[test]
fn svg_entity_bomb_still_corrupt_fast() {
    let mut s = String::from("<?xml version=\"1.0\"?><!--<svg--><!DOCTYPE svg [<!ENTITY big \"");
    s.push_str(&"A".repeat(10_000));
    s.push_str("\"><!ENTITY a \"");
    s.push_str(&"&big;".repeat(250));
    s.push_str("\">]><svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1\" height=\"1\"><desc>");
    s.push_str(&"&a;".repeat(40));
    s.push_str("</desc></svg>");
    let start = Instant::now();
    let r = probe(s.as_bytes(), &lim());
    assert!(start.elapsed() < Duration::from_secs(2));
    assert!(matches!(r, Err(ForgeError::Corrupt(_))), "{r:?}");
}

#[test]
fn svg_non_utf8_is_corrupt() {
    let r = probe(b"<svg width=\"1\" height=\"1\" a=\"\xFF\"/>", &lim());
    assert_eq!(r, Err(ForgeError::Corrupt("svg is not utf-8")));
}

fn svg(attrs: &str) -> Vec<u8> {
    format!("<svg xmlns=\"http://www.w3.org/2000/svg\" {attrs}/>").into_bytes()
}

#[test]
fn svg_percent_multiplies_viewbox() {
    assert_eq!(
        size(probe(
            &svg("width=\"1000000%\" height=\"50%\" viewBox=\"0 0 30 20\""),
            &lim()
        )),
        (300_000, 10)
    );
}

#[test]
fn svg_one_sided_width_uses_viewbox_for_missing_side() {
    assert_eq!(
        size(probe(&svg("width=\"1\" viewBox=\"0 0 100 50\""), &lim())),
        (1, 50)
    );
    assert_eq!(
        size(probe(&svg("height=\"7\" viewBox=\"0 0 100 50\""), &lim())),
        (100, 7)
    );
}

#[test]
fn svg_no_viewbox_one_side_is_corrupt() {
    for a in [
        "width=\"10\"",
        "height=\"10\"",
        "width=\"50%\" height=\"50%\"",
    ] {
        assert_eq!(
            probe(&svg(a), &lim()),
            Err(ForgeError::Corrupt("svg has no size")),
            "{a}"
        );
    }
}

#[test]
fn svg_zero_or_negative_size_is_corrupt() {
    for a in [
        "width=\"0\" height=\"5\"",
        "width=\"-3\" height=\"5\"",
        "width=\"5\" height=\"0\" viewBox=\"0 0 9 9\"",
        "width=\"-1\" viewBox=\"0 0 9 9\"",
    ] {
        assert_eq!(
            probe(&svg(a), &lim()),
            Err(ForgeError::Corrupt("svg has no size")),
            "{a}"
        );
    }
}

/// usvg rebuilds the viewBox in f32 (`right = x + w`) and drops it unless `left < right`;
/// the probe must not under-report what the rasteriser will produce.
#[test]
fn svg_viewbox_is_checked_in_f32_like_usvg() {
    for a in [
        "width=\"40000%\" height=\"40000%\" viewBox=\"0 0 1e-50 1e-50\"",
        "width=\"40000%\" height=\"40000%\" viewBox=\"1000000 1000000 0.01 0.01\"",
        "width=\"100%\" height=\"100%\" viewBox=\"16777216 0 1 1\"",
    ] {
        assert_eq!(
            probe(&svg(a), &lim()),
            Err(ForgeError::Corrupt("svg has no size")),
            "{a}"
        );
    }
    // f32: 1000000 + 0.032 rounds to 1000000.0625, so the box is 0.0625 wide (usvg 437.5).
    assert_eq!(
        size(probe(
            &svg("width=\"700000%\" height=\"700000%\" viewBox=\"1000000 1000000 0.032 0.032\""),
            &lim()
        )),
        (438, 438)
    );
    // Explicit px sides ignore an invalid viewBox, as in usvg.
    assert_eq!(
        size(probe(
            &svg("width=\"5\" height=\"6\" viewBox=\"0 0 1e-50 1e-50\""),
            &lim()
        )),
        (5, 6)
    );
}

/// usvg reads `width`/`height`/`viewBox` from the plain, SVG, XLink and XML namespaces (first one in document
/// order wins) and ignores every other namespace; the probe must see the same document size.
#[test]
fn svg_size_attributes_follow_usvg_namespace_rules() {
    let svg = |attrs: &str| {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:s=\"http://www.w3.org/2000/svg\" xmlns:n=\"urn:x\" {attrs}/>"
        )
        .into_bytes()
    };
    // SVG-namespaced size, no plain one
    assert_eq!(
        size(on_small_stack(svg("s:width=\"60\" s:height=\"40\""))),
        (60, 40)
    );
    // the first accepted one in document order wins over a later plain one
    assert_eq!(
        size(on_small_stack(svg(
            "s:width=\"60\" width=\"7\" height=\"40\""
        ))),
        (60, 40)
    );
    // an unknown namespace is ignored
    assert_eq!(
        size(on_small_stack(svg(
            "n:width=\"60\" width=\"7\" height=\"40\""
        ))),
        (7, 40)
    );
    // a huge SVG-namespaced size is refused by the probe itself, not only later
    let huge = on_small_stack(svg("s:width=\"60000\" s:height=\"60000\""));
    assert!(
        matches!(huge, Err(ForgeError::TooManyPixels { .. })),
        "{huge:?}"
    );
}
