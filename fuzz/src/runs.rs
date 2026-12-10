//! Target bodies as plain functions. `fuzz_targets/*.rs` call these from `fuzz_target!`;
//! the smoke test calls them over deterministic mutations. A panic or a failed assert is a
//! finding. This file must stay free of `crate::` paths (it is also `#[path]`-included).

use image_forge_core::edit::{Recipe, Rect};
use image_forge_core::{Format, Limits, Options, convert, probe};
use image_forge_stats::{FORMATS, MAX_EVENTS, aggregate, parse_events};

/// `probe` must never panic or hang, whatever the bytes.
pub fn probe_run(data: &[u8]) {
    let _ = probe(data, &Limits::default());
}

/// Formats `convert` can write, in a fixed order (the first input byte indexes this).
fn writable() -> Vec<Format> {
    Format::ALL
        .into_iter()
        .filter(|f| f.core_writes())
        .collect()
}

/// Pixels above which the AVIF target is skipped (rav1e takes seconds per megapixel).
const AVIF_FUZZ_PIXELS: u64 = 20_000;

/// Two conversions of the same bytes: (1) always PNG with a 4 MP limit; (2) the target and
/// a few options picked from the first byte, the rest being the image. SVG is rendered
/// small so one input stays fast. AVIF is a target only for small decoded images.
pub fn convert_run(data: &[u8]) {
    let limits = Limits {
        max_pixels: 4_000_000,
        ..Limits::default()
    };
    let body = data.get(1..).unwrap_or(&[]);
    let _ = convert(
        body,
        &Options {
            target: Format::Png,
            ..Options::default()
        },
        &limits,
    );
    let Some(&sel) = data.first() else { return };
    let targets = writable();
    let Some(&target) = targets.get(usize::from(sel) % targets.len()) else {
        return;
    };
    if target == Format::Avif {
        let small = probe(body, &limits)
            .map(|p| u64::from(p.width) * u64::from(p.height) <= AVIF_FUZZ_PIXELS)
            .unwrap_or(false);
        if !small {
            return;
        }
    }
    let opts = Options {
        target,
        quality: sel.wrapping_mul(7) % 101,
        max_width: (sel & 0x80 != 0).then(|| u32::from(sel & 0x3F) + 1),
        max_height: (sel & 0x40 != 0).then(|| u32::from(sel & 0x1F) + 1),
        background: [sel, sel.rotate_left(3), sel.rotate_left(5)],
        svg_width: Some(64 + u32::from(sel & 0x0F) * 16),
        // edits take their numbers from the same byte: wild crops, quarter turns, extreme tone values
        recipe: (sel & 0x20 != 0).then(|| Recipe {
            crop: (sel & 0x10 != 0).then(|| Rect {
                x: u32::from(sel) * 16_777_259,
                y: u32::from(sel.rotate_left(2)),
                w: u32::from(sel.rotate_left(4)) * 3,
                h: u32::from(sel.rotate_left(6)) % 7,
            }),
            rotate: 90 * u16::from(sel & 3),
            flip_h: sel & 4 != 0,
            flip_v: sel & 8 != 0,
            exposure: f32::from(sel as i8) / 20.0,
            contrast: f32::from(sel.rotate_left(1) as i8) / 100.0,
            saturation: f32::from(sel.rotate_left(3) as i8) / 100.0,
            temperature: f32::from(sel.rotate_left(5) as i8) / 100.0,
            curve: vec![
                (0.0, f32::from(sel) / 255.0),
                (f32::from(sel & 0x0F) / 15.0, 0.5),
                (1.0, 1.0),
            ],
            ..Recipe::default()
        }),
    };
    let _ = convert(body, &opts, &limits);
}

/// `parse_events` must never panic; every `Ok` result must satisfy the endpoint's
/// invariants and `aggregate` must preserve the totals.
pub fn stats_parse_events_run(data: &[u8]) {
    let Ok(events) = parse_events(data) else {
        return;
    };
    assert!(events.len() <= MAX_EVENTS, "more than MAX_EVENTS events");
    for e in &events {
        assert!(FORMATS.contains(&e.src.as_str()), "src not on allow-list");
        assert!(FORMATS.contains(&e.dst.as_str()), "dst not on allow-list");
    }
    let counters = aggregate(&events);
    let ok = counters.iter().map(|c| u64::from(c.ok)).sum::<u64>();
    let failed = counters.iter().map(|c| u64::from(c.failed)).sum::<u64>();
    let want_ok = events.iter().filter(|e| e.ok).count() as u64;
    assert_eq!(ok, want_ok, "aggregate lost ok events");
    assert_eq!(
        failed,
        events.len() as u64 - want_ok,
        "aggregate lost failed events"
    );
    assert!(
        counters
            .windows(2)
            .all(|w| (w[0].src, w[0].dst) < (w[1].src, w[1].dst)),
        "aggregate not sorted or has duplicate pairs"
    );
}

/// Metadata reading and stripping: never a panic, anything that inspects also strips, and the stripped file
/// inspects again without position, XMP or IPTC and keeps its container format.
pub fn meta_run(data: &[u8]) {
    use image_forge_core::img_meta;
    if let Ok(info) = img_meta::inspect(data) {
        let stripped = img_meta::strip(data, true).expect("a file that inspects also strips");
        let again = img_meta::inspect(&stripped).expect("a stripped file inspects");
        assert!(!again.has_gps && !again.has_xmp && !again.has_iptc && again.gps.is_none());
        assert_eq!(again.format, info.format);
    }
    let _ = img_meta::strip(data, false);
}
