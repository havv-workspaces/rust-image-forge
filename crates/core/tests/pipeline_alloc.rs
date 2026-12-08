//! Peak-allocation checks for the converter. A counting global allocator measures the
//! peak delta; tests in this binary serialise on `LOCK` so they do not pollute each other.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "fixtures.rs"]
mod fixtures;

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use image_forge_core::{ForgeError, Format, Limits, Options, convert, prepare_rgba};

struct Counting;
static CUR: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static COUNT: AtomicUsize = AtomicUsize::new(0);
static LOCK: Mutex<()> = Mutex::new(());

fn grow(n: usize) {
    COUNT.fetch_add(1, Relaxed);
    let now = CUR.fetch_add(n, Relaxed) + n;
    PEAK.fetch_max(now, Relaxed);
}

// SAFETY: pure delegation to the system allocator plus counters.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        grow(l.size());
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        grow(l.size());
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        CUR.fetch_sub(l.size(), Relaxed);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        if new >= l.size() {
            grow(new - l.size());
        } else {
            COUNT.fetch_add(1, Relaxed);
            CUR.fetch_sub(l.size() - new, Relaxed);
        }
        unsafe { System.realloc(p, l, new) }
    }
}

#[global_allocator]
static A: Counting = Counting;

struct Measured {
    result: Result<Vec<u8>, ForgeError>,
    peak: usize,
    allocs: usize,
    took: Duration,
}

fn measure(input: &[u8], target: Format) -> Measured {
    let opts = Options {
        target,
        ..Options::default()
    };
    let base = CUR.load(Relaxed);
    PEAK.store(base, Relaxed);
    COUNT.store(0, Relaxed);
    let start = Instant::now();
    let result = convert(input, &opts, &Limits::default());
    let took = start.elapsed();
    Measured {
        result,
        peak: PEAK.load(Relaxed) - base,
        allocs: COUNT.load(Relaxed),
        took,
    }
}

const MIB: usize = 1 << 20;

/// Real divergence: a GIF's logical screen (what probe and `GifDecoder::dimensions()`
/// report) is 1x1, but its first frame claims far more. The frame must be refused before
/// any frame-sized buffer is allocated. (For PNG/JPEG/etc. probe and decoder read the
/// same header, so no divergent input exists there; SVG and ICO have their own tests.)
#[test]
fn limits_use_real_decoder_size_not_probe() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gif = fixtures::gif_with_big_frame(10_000, 9_999);
    assert_eq!(gif.len(), 35);
    let p = image_forge_core::probe(&gif, &Limits::default()).unwrap();
    assert_eq!((p.width, p.height), (1, 1));
    let m = measure(&gif, Format::Png);
    assert_eq!(
        m.result,
        Err(ForgeError::TooManyPixels { pixels: 99_990_000 })
    );
    assert!(m.peak < 4 * MIB, "peak {} bytes", m.peak);
}

#[test]
fn gif_frame_larger_than_screen_is_refused_before_allocation() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // 4000x4000 is within max_pixels but far larger than the 1x1 screen
    let m = measure(&fixtures::gif_with_big_frame(4000, 4000), Format::Png);
    assert_eq!(
        m.result.as_ref().map_err(|e| e.code()).err(),
        Some("corrupt")
    );
    assert!(m.peak < 4 * MIB, "peak {} bytes", m.peak);
    // a JPEG whose header is over the limit is refused from the header too
    let m = measure(&fixtures::jpeg_with_sof_dims(20_000, 20_000), Format::Png);
    assert_eq!(
        m.result,
        Err(ForgeError::TooManyPixels {
            pixels: 400_000_000
        })
    );
    assert!(m.peak < 4 * MIB, "peak {} bytes", m.peak);
}

fn measure_resize(w: u32, h: u32, max_width: u32) -> (usize, (u32, u32)) {
    let src = vec![128u8; (w * h * 4) as usize];
    let opts = Options {
        max_width: Some(max_width),
        ..Options::default()
    };
    let base = CUR.load(Relaxed);
    PEAK.store(base, Relaxed);
    let img = prepare_rgba(src, w, h, &opts, &Limits::default()).unwrap();
    // `base` already includes the source buffer, which prepare_rgba consumes
    (PEAK.load(Relaxed) - base, img.dimensions())
}

/// Resize memory: at most the destination RGBA buffer plus O(row) scratch on top of the
/// source (no full-size float intermediate).
#[test]
fn resize_adds_only_destination_plus_rows() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for (w, h, mw) in [(2000u32, 1500u32, 1999u32), (2000, 1500, 250)] {
        let (peak, (dw, dh)) = measure_resize(w, h, mw);
        let dest = dw as usize * dh as usize * 4;
        println!("resize {w}x{h} -> {dw}x{dh}: peak +{peak} bytes (dest {dest})");
        assert!(
            peak <= dest + 2 * MIB,
            "{w}x{h} -> {dw}x{dh}: peak {peak}, dest {dest}"
        );
    }
}

/// Release-only measurement for the 8000x6000 case:
/// `cargo test --release --test pipeline_alloc -- --ignored --nocapture`.
#[test]
#[ignore]
fn resize_8000x6000_peak() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for mw in [7999u32, 1000] {
        let start = Instant::now();
        let (peak, (dw, dh)) = measure_resize(8000, 6000, mw);
        let dest = dw as usize * dh as usize * 4;
        println!(
            "resize 8000x6000 -> {dw}x{dh}: peak +{:.1} MiB (dest {:.1} MiB), {:?}",
            peak as f64 / MIB as f64,
            dest as f64 / MIB as f64,
            start.elapsed()
        );
        assert!(peak <= dest + 8 * MIB);
    }
}

/// simplecss clones the declaration list for every selector of a list; the style sheet
/// must be refused before usvg builds anything.
#[test]
fn css_selector_list_clone_is_refused_early() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 100 100\"><style>{}*{{{}}}</style><g/></svg>",
        "*,".repeat(200),
        "a:b;".repeat(60_000)
    );
    let m = measure(svg.as_bytes(), Format::Png);
    assert_eq!(
        m.result,
        Err(ForgeError::Corrupt("svg stylesheet too complex"))
    );
    assert!(m.peak < 16 * MIB, "peak {} bytes", m.peak);
    assert!(m.took < Duration::from_secs(2), "{:?}", m.took);
}

#[test]
fn ico_png_iccp_bomb_is_not_inflated_in_convert() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let png = fixtures::png_with_big_iccp(64 << 20);
    assert!(png.len() < 200_000);
    for (name, input) in [
        ("png", png.clone()),
        ("ico", fixtures::ico_with_png(1, 1, &png)),
    ] {
        let m = measure(&input, Format::Png);
        let out = m.result.unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert!(!out.is_empty());
        // The 64 MiB profile is never inflated: the probe's header read has a 16 MiB
        // budget and the PNG decoder an 8 MiB metadata budget; both drop the profile.
        assert!(m.peak < 20 * MIB, "{name}: peak {} bytes", m.peak);
    }
}

#[test]
fn ico_bmp_with_huge_inner_header_is_refused_before_allocation() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // inner header claims 8000x8000 behind a 16x16 directory entry
    let m = measure(
        &fixtures::ico_bmp_raw(&[(16, 16, 8000, 16_000)]),
        Format::Png,
    );
    assert!(
        matches!(m.result, Err(ForgeError::TooManyPixels { .. })),
        "{:?}",
        m.result
    );
    assert!(m.peak < 4 * MIB, "peak {}", m.peak);
    // within the pixel limit (7000x7000) but no pixel data: refused before the
    // 196 MB output buffer is allocated
    let m = measure(&fixtures::ico_bmp_raw(&[(0, 0, 7000, 14_000)]), Format::Png);
    assert_eq!(
        m.result.as_ref().map_err(|e| e.code()).err(),
        Some("corrupt")
    );
    assert!(m.peak < 4 * MIB, "peak {}", m.peak);
}

/// Measurement only (slow in debug): `cargo test --release --test pipeline_alloc -- --ignored --nocapture`.
#[test]
#[ignore]
fn measure_4000x3000_jpeg_to_png() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let jpg = fixtures::jpeg(4000, 3000, 85);
    let m = measure(&jpg, Format::Png);
    let out = m.result.unwrap();
    println!(
        "4000x3000 JPEG ({} bytes) -> PNG ({} bytes): peak {:.1} MiB, {} allocations, {:?}",
        jpg.len(),
        out.len(),
        m.peak as f64 / MIB as f64,
        m.allocs,
        m.took
    );
    // decoded RGB8 (36 MB) + RGBA8 (48 MB) + PNG output; anything near 2x of that is a regression
    assert!(m.peak < 160 * MIB, "peak {}", m.peak);
}

/// The round-3 re-review reproducers (declaration-value desync) are refused by the
/// pre-pass: no usvg tree, no cloned declaration lists.
#[test]
fn css_value_desync_reproducers_are_refused_with_small_peak() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for (name, svg) in fixtures::value_desync_reproducers() {
        let mut best = Duration::MAX;
        for _ in 0..3 {
            let m = measure(svg.as_bytes(), Format::Png);
            assert_eq!(
                m.result,
                Err(ForgeError::Corrupt("svg stylesheet too complex")),
                "{name}"
            );
            assert!(m.peak < 16 * MIB, "{name}: peak {} bytes", m.peak);
            best = best.min(m.took);
        }
        assert!(best < Duration::from_millis(250), "{name}: {best:?}");
    }
}

/// `<use>` copies are counted before usvg runs: refused with a small peak.
#[test]
fn css_use_amplification_is_refused_with_small_peak() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for (name, svg) in fixtures::use_amplification_reproducers() {
        let mut best = Duration::MAX;
        for _ in 0..3 {
            let m = measure(svg.as_bytes(), Format::Png);
            assert_eq!(
                m.result,
                Err(ForgeError::Corrupt("svg stylesheet too complex")),
                "{name}"
            );
            assert!(m.peak < 16 * MIB, "{name}: peak {} bytes", m.peak);
            best = best.min(m.took);
        }
        assert!(best < Duration::from_millis(250), "{name}: {best:?}");
    }
}

/// Attributes usvg keeps for style-sheet declarations stay within the memory budget:
/// over the cap is refused before usvg (peak < 32 MiB), just under it renders
/// (peak < 256 MiB).
#[test]
fn css_attribute_memory_peak() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let over = fixtures::distinct_attrs_svg(55, 181_768);
    let m = measure(over.as_bytes(), Format::Png);
    assert_eq!(
        m.result,
        Err(ForgeError::Corrupt("svg stylesheet too complex"))
    );
    assert!(m.peak < 32 * MIB, "over: peak {} bytes", m.peak);
    let under = fixtures::distinct_attrs_svg(55, 36_000);
    let m = measure(under.as_bytes(), Format::Png);
    assert!(m.result.is_ok(), "{:?}", m.result.err());
    assert!(m.peak < 256 * MIB, "under: peak {} bytes", m.peak);
    eprintln!(
        "under the cap: peak {:.1} MiB, {:?}",
        m.peak as f64 / MIB as f64,
        m.took
    );
}

/// Attribute copies through `<use>` and simplecss error-position work are refused before
/// usvg runs.
#[test]
fn attribute_copies_and_error_positions_are_refused_with_small_peak() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for (name, svg, msg) in fixtures::attribute_and_position_reproducers() {
        let m = measure(svg.as_bytes(), Format::Png);
        assert_eq!(m.result, Err(ForgeError::Corrupt(msg)), "{name}");
        assert!(m.peak < 32 * MIB, "{name}: peak {} bytes", m.peak);
        assert!(m.took < Duration::from_secs(2), "{name}: {:?}", m.took);
    }
}

/// Round-6 reproducers are refused before usvg builds anything.
#[test]
fn round6_reproducers_are_refused_with_small_peak() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for (name, svg, msg) in fixtures::round6_reproducers() {
        let mut best = Duration::MAX;
        for _ in 0..3 {
            let m = measure(svg.as_bytes(), Format::Png);
            assert_eq!(m.result, Err(ForgeError::Corrupt(msg)), "{name}");
            assert!(m.peak < 24 * MIB, "{name}: peak {} bytes", m.peak);
            best = best.min(m.took);
        }
        assert!(best < Duration::from_millis(250), "{name}: {best:?}");
    }
}

/// Close-out reproducers are refused in the pre-pass; whitespace between elements of a
/// reused group is not charged as text, so the pretty-printed group renders.
#[test]
fn closeout_reproducers_peak_and_pretty_group() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for (name, svg) in fixtures::closeout_reproducers() {
        let mut best = Duration::MAX;
        for _ in 0..3 {
            let m = measure(svg.as_bytes(), Format::Png);
            assert_eq!(
                m.result,
                Err(ForgeError::Corrupt("svg too complex")),
                "{name}"
            );
            assert!(m.peak < 24 * MIB, "{name}: peak {} bytes", m.peak);
            best = best.min(m.took);
        }
        assert!(best < Duration::from_millis(250), "{name}: {best:?}");
    }
    let m = measure(fixtures::pretty_group_use().as_bytes(), Format::Png);
    assert!(m.result.is_ok(), "{:?}", m.result.err());
    assert!(m.peak < 160 * MIB, "pretty group: peak {} bytes", m.peak);
    eprintln!(
        "pretty group: peak {:.1} MiB, {:?}",
        m.peak as f64 / MIB as f64,
        m.took
    );
}

/// Measurement only: a 50 MP-class input (8000x6000 = 48 MP, just under the default
/// 50 MP limit). `cargo test --release --test pipeline_alloc -- --ignored --nocapture`.
#[test]
#[ignore]
fn measure_8000x6000_jpeg_to_png_and_jpeg() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let jpg = fixtures::jpeg(8000, 6000, 85);
    for target in [Format::Png, Format::Jpeg] {
        let m = measure(&jpg, target);
        let out = m.result.unwrap();
        println!(
            "8000x6000 JPEG ({} bytes) -> {} ({} bytes): peak {:.1} MiB, {} allocations, {:?}",
            jpg.len(),
            target.name(),
            out.len(),
            m.peak as f64 / MIB as f64,
            m.allocs,
            m.took
        );
    }
}
