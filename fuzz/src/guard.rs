//! Global allocator for the fuzz targets: a single allocation above 256 MiB aborts the
//! process, so memory bombs show up as crashes instead of silently using gigabytes.
//! Use it with `#[global_allocator] static A: image_forge_fuzz::guard::Guard = ...;`.

use std::alloc::{GlobalAlloc, Layout, System};

/// Largest single allocation a fuzz input may cause.
pub const MAX_SINGLE_ALLOC: usize = 256 << 20;

pub struct Guard;

fn check(size: usize) {
    if size > MAX_SINGLE_ALLOC {
        // `abort` (not panic): a panic inside the allocator would unwind through it.
        std::process::abort();
    }
}

// SAFETY: pure delegation to the system allocator after a size check.
unsafe impl GlobalAlloc for Guard {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        check(l.size());
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        check(l.size());
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        check(new);
        unsafe { System.realloc(p, l, new) }
    }
}
