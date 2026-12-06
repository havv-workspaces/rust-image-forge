//! Peak-allocation checks for the converter. A counting global allocator measures the
//! peak delta; tests in this binary serialise on `LOCK` so they do not pollute each other.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "fixtures.rs"]
mod fixtures;

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use image_forge_core::{ForgeError, Format, Limits, Options, convert};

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

/// The probe and the decoder read the same JPEG header here, so this proves that the
/// refusal happens from header data with no pixel-sized allocation (a few MiB at most).
#[test]
fn limits_use_real_decoder_size_not_probe() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let jpg = fixtures::jpeg_with_sof_dims(20_000, 20_000);
    assert!(jpg.len() < 4096);
    let m = measure(&jpg, Format::Png);
    assert_eq!(
        m.result,
        Err(ForgeError::TooManyPixels {
            pixels: 400_000_000
        })
    );
    assert!(m.peak < 4 * MIB, "peak {} bytes", m.peak);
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
