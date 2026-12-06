//! Peak-allocation check for the probe. Own test binary with ONE test so the counting
//! global allocator is not polluted by parallel tests.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "fixtures.rs"]
mod fixtures;

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use image_forge_core::{Format, Limits, Probe, probe};

struct Counting;
static CUR: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn grow(n: usize) {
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
            CUR.fetch_sub(l.size() - new, Relaxed);
        }
        unsafe { System.realloc(p, l, new) }
    }
}

#[global_allocator]
static A: Counting = Counting;

fn measure(input: &[u8]) -> (Result<Probe, image_forge_core::ForgeError>, usize) {
    let base = CUR.load(Relaxed);
    PEAK.store(base, Relaxed);
    let start = Instant::now();
    let r = probe(input, &Limits::default());
    let peak_delta = PEAK.load(Relaxed) - base;
    assert!(start.elapsed() < Duration::from_secs(2));
    (r, peak_delta)
}

#[test]
fn iccp_bombs_stay_within_budget() {
    let png = fixtures::png_with_big_iccp(64 << 20); // inflates to 64 MiB
    assert!(
        png.len() < 200_000,
        "fixture must stay small, got {}",
        png.len()
    );
    let ico = fixtures::ico_with_png(0, 0, &png);

    let (r, peak) = measure(&png);
    assert!(peak < (24 << 20), "png peak allocation {peak} bytes");
    assert_eq!(
        r,
        Ok(Probe {
            format: Format::Png,
            width: 1,
            height: 1,
            animated: false
        })
    );

    let (r, peak) = measure(&ico);
    assert!(peak < (24 << 20), "ico peak allocation {peak} bytes");
    assert_eq!(
        r,
        Ok(Probe {
            format: Format::Ico,
            width: 1,
            height: 1,
            animated: false
        })
    );

    // ICO directory/header tricks must not allocate anything noticeable.
    let cases = [
        fixtures::ico_bmp_raw(&[(0, 0, 12_000, 24_000)]),
        fixtures::ico_bmp_raw(&[(16, 16, 8000, 16_000)]),
        fixtures::ico_bmp_raw(&[(16, 16, 16, 32), (16, 16, 8000, 16_000)]),
        fixtures::ico_with_entries(300),
    ];
    for (i, ico) in cases.iter().enumerate() {
        let (r, peak) = measure(ico);
        assert!(peak < (4 << 20), "case {i}: peak {peak}");
        assert!(r.is_err(), "case {i}: {r:?}");
    }
}
