//! Deterministic mutation smoke test for the fuzz targets.
//!
//! The libFuzzer entry points live in `fuzz/fuzz_targets/` and need nightly + libFuzzer
//! (built in CI only). Their bodies are the plain functions in `fuzz/src/runs.rs`; this
//! test includes that file (and the seed generator) by path and runs every function over
//! thousands of mutated seeds, so a regression of the "never panic, never blow up" rules
//! shows up in `cargo test --workspace` on stable. It lives in the stats crate because
//! that crate already has the core crate as a dev-dependency.
//!
//! Each input is also checked for time (5 s release / 20 s debug) and memory (peak below
//! 300 MiB, no single allocation above the fuzz crate's 256 MiB guard), measured with a
//! counting global allocator. A violation is a real finding: do not loosen the limits.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

#[path = "../../../fuzz/src/runs.rs"]
mod runs;
#[path = "../../../fuzz/src/seeds.rs"]
mod seeds;

use std::alloc::{GlobalAlloc, Layout, System};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use seeds::{Kind, Seed};

struct Counting;
static CUR: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static BIGGEST: AtomicUsize = AtomicUsize::new(0);
static LOCK: Mutex<()> = Mutex::new(());

fn grow(n: usize, single: usize) {
    let now = CUR.fetch_add(n, Relaxed) + n;
    PEAK.fetch_max(now, Relaxed);
    BIGGEST.fetch_max(single, Relaxed);
}

// SAFETY: pure delegation to the system allocator plus counters.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        grow(l.size(), l.size());
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        grow(l.size(), l.size());
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        CUR.fetch_sub(l.size(), Relaxed);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        if new >= l.size() {
            grow(new - l.size(), new);
        } else {
            CUR.fetch_sub(l.size() - new, Relaxed);
        }
        unsafe { System.realloc(p, l, new) }
    }
}

#[global_allocator]
static A: Counting = Counting;

const MIB: usize = 1 << 20;
const MAX_PEAK: usize = 300 * MIB;
const MAX_SINGLE: usize = 256 * MIB;
fn max_time() -> Duration {
    if cfg!(debug_assertions) {
        Duration::from_secs(20)
    } else {
        Duration::from_secs(5)
    }
}

/// xorshift64* (fixed seeds: the input set is the same on every run).
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
    /// Position in `len` bytes; half the time inside the first 64 (headers).
    fn pos(&mut self, len: usize) -> usize {
        if self.below(2) == 0 {
            self.below(len.min(64))
        } else {
            self.below(len)
        }
    }
}

const INTERESTING: [&[u8]; 8] = [
    &[0x00],
    &[0xFF],
    &[0x7F],
    &[0x80],
    &[0xFF, 0xFF],
    &[0xFF, 0xFF, 0xFF, 0x7F],
    &[0xFF, 0xFF, 0xFF, 0xFF],
    &[0x00, 0x00, 0x00, 0x80],
];

const NUMBERS: [&str; 9] = [
    "0",
    "-1",
    "99999",
    "1e9",
    "1e38",
    "NaN",
    "4294967296",
    "65536",
    "100000000",
];

fn mutate(rng: &mut Rng, base: &[u8], kind: Kind, donors: &[Vec<u8>]) -> Vec<u8> {
    let mut d = base.to_vec();
    for _ in 0..1 + rng.below(3) {
        if d.is_empty() {
            d.push(rng.next() as u8);
        }
        match rng.below(9) {
            0 => {
                let p = rng.pos(d.len());
                d[p] ^= 1 << rng.below(8);
            }
            1 => {
                let p = rng.pos(d.len());
                d[p] = rng.next() as u8;
            }
            2 => {
                let n = rng.below(d.len());
                d.truncate(n);
            }
            3 => {
                if let Some(donor) = donors.get(rng.below(donors.len().max(1))) {
                    let a = rng.below(donor.len());
                    let b = (a + 1 + rng.below(64)).min(donor.len());
                    let at = rng.pos(d.len() + 1);
                    let chunk = donor[a..b].to_vec();
                    d.splice(at..at, chunk);
                }
            }
            4 => {
                let at = rng.pos(d.len() + 1);
                let n = 1 + rng.below(16);
                let bytes: Vec<u8> = (0..n).map(|_| rng.next() as u8).collect();
                d.splice(at..at, bytes);
            }
            5 => {
                let a = rng.below(d.len());
                let b = (a + 1 + rng.below(32)).min(d.len());
                d.drain(a..b);
            }
            6 => {
                let a = rng.below(d.len());
                let b = (a + 1 + rng.below(48)).min(d.len());
                let chunk = d[a..b].to_vec();
                let times = 1 + rng.below(if kind == Kind::Svg { 60 } else { 4 });
                let mut ins = Vec::new();
                for _ in 0..times {
                    ins.extend_from_slice(&chunk);
                }
                d.splice(b..b, ins);
            }
            7 => {
                // overwrite header-ish fields with boundary values
                let v = INTERESTING[rng.below(INTERESTING.len())];
                let limit = match kind {
                    Kind::Ico => 6 + 16 * 3,
                    Kind::Gif => 40,
                    _ => 64,
                };
                let p = rng.below(d.len().min(limit));
                for (i, b) in v.iter().enumerate() {
                    if let Some(x) = d.get_mut(p + i) {
                        *x = *b;
                    }
                }
            }
            _ => {
                // replace one number (digit run) with a hostile one; text formats only
                if matches!(kind, Kind::Svg | Kind::Json) {
                    let mut runs: Vec<(usize, usize)> = Vec::new();
                    let mut i = 0;
                    while i < d.len() {
                        if d[i].is_ascii_digit() {
                            let s = i;
                            while i < d.len() && d[i].is_ascii_digit() {
                                i += 1;
                            }
                            runs.push((s, i));
                        } else {
                            i += 1;
                        }
                    }
                    if !runs.is_empty() {
                        let (s, e) = runs[rng.below(runs.len())];
                        let n = NUMBERS[rng.below(NUMBERS.len())];
                        d.splice(s..e, n.bytes());
                    }
                } else {
                    let p = rng.below(d.len());
                    d[p] = d[p].wrapping_add(1);
                }
            }
        }
    }
    d
}

fn hex(data: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    for b in data.iter().take(4096) {
        let _ = write!(s, "{b:02x}");
    }
    if data.len() > 4096 {
        s.push_str("...");
    }
    s
}

/// Runs `f` on `input` with panic, time and memory guards.
fn guarded(name: &str, f: fn(&[u8]), input: &[u8]) {
    let base = CUR.load(Relaxed);
    PEAK.store(base, Relaxed);
    BIGGEST.store(0, Relaxed);
    let start = Instant::now();
    let res = catch_unwind(AssertUnwindSafe(|| f(input)));
    let took = start.elapsed();
    let peak = PEAK.load(Relaxed).saturating_sub(base);
    let biggest = BIGGEST.load(Relaxed);
    if let Err(e) = res {
        let msg = e
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| e.downcast_ref::<&str>().map(|s| (*s).to_owned()))
            .unwrap_or_default();
        panic!(
            "{name} panicked ({msg}) on input ({} bytes) hex: {}",
            input.len(),
            hex(input)
        );
    }
    assert!(
        took < max_time(),
        "{name} took {took:?} on input ({} bytes) hex: {}",
        input.len(),
        hex(input)
    );
    assert!(
        peak < MAX_PEAK && biggest <= MAX_SINGLE,
        "{name} peak {} MiB, biggest allocation {} MiB on input ({} bytes) hex: {}",
        peak / MIB,
        biggest / MIB,
        input.len(),
        hex(input)
    );
}

/// `count` deterministic inputs from `seeds` (cycled), passed through `prep` (e.g. to add
/// the convert mode byte, given the input index).
fn drive(
    name: &str,
    f: fn(&[u8]),
    seeds: &[Seed],
    rng_seed: u64,
    count: usize,
    prep: fn(usize, Vec<u8>) -> Vec<u8>,
) {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    assert!(!seeds.is_empty(), "{name}: no seeds");
    let mut rng = Rng(rng_seed);
    let donors: Vec<Vec<u8>> = seeds.iter().map(|s| s.bytes.clone()).collect();
    // unmutated seeds first: they must be handled too
    for (i, s) in seeds.iter().enumerate() {
        guarded(name, f, &prep(i, s.bytes.clone()));
    }
    for i in 0..count {
        let s = &seeds[i % seeds.len()];
        let m = mutate(&mut rng, &s.bytes, s.kind, &donors);
        guarded(name, f, &prep(i, m));
    }
}

fn plain(_: usize, d: Vec<u8>) -> Vec<u8> {
    d
}
/// Convert target: first byte selects the output format (cycles through all of them).
fn with_mode(i: usize, d: Vec<u8>) -> Vec<u8> {
    let mut v = vec![(i % 251) as u8];
    v.extend(d);
    v
}

fn of_kind(all: Vec<Seed>, kinds: &[Kind]) -> Vec<Seed> {
    all.into_iter()
        .filter(|s| kinds.contains(&s.kind))
        .collect()
}

#[test]
fn probe_survives_mutated_images() {
    drive(
        "probe",
        runs::probe_run,
        &seeds::image_seeds(),
        1,
        600,
        plain,
    );
}

#[test]
fn convert_survives_mutated_images_in_every_target() {
    drive(
        "convert",
        runs::convert_run,
        &seeds::image_seeds(),
        2,
        400,
        with_mode,
    );
}

#[test]
fn metadata_reading_and_stripping_survive_mutated_images() {
    drive("meta", runs::meta_run, &seeds::image_seeds(), 9, 600, plain);
}

#[test]
fn stats_parse_events_survives_mutated_json() {
    drive(
        "stats_parse_events",
        runs::stats_parse_events_run,
        &seeds::json_event_seeds(),
        3,
        500,
        plain,
    );
}

/// ICO directory parser: entry count, offsets, sizes, BMP inner headers, PNG entries.
#[test]
fn ico_paths_survive_mutation() {
    let s = of_kind(seeds::image_seeds(), &[Kind::Ico]);
    drive("probe(ico)", runs::probe_run, &s, 4, 200, plain);
    drive("convert(ico)", runs::convert_run, &s, 5, 200, with_mode);
}

/// SVG pre-pass, CSS parser, `<use>` and reference analysis.
#[test]
fn svg_paths_survive_mutation() {
    let s = of_kind(seeds::image_seeds(), &[Kind::Svg]);
    drive("probe(svg)", runs::probe_run, &s, 6, 150, plain);
    drive("convert(svg)", runs::convert_run, &s, 7, 250, with_mode);
}

/// GIF screen/frame bounds.
#[test]
fn gif_paths_survive_mutation() {
    let s = of_kind(seeds::image_seeds(), &[Kind::Gif]);
    drive("convert(gif)", runs::convert_run, &s, 8, 200, with_mode);
}

#[test]
fn seeds_cover_every_writable_format_and_the_hardened_inputs() {
    let all = seeds::image_seeds();
    for kind in [Kind::Raster, Kind::Gif, Kind::Ico, Kind::Svg] {
        assert!(all.iter().any(|s| s.kind == kind), "{kind:?}");
    }
    // every format the converter writes is sniffed back from its seed
    for f in image_forge_core::Format::ALL {
        if f.core_writes() {
            let seed = all.iter().find(|s| s.name == format!("tiny-{}", f.name()));
            let seed = seed.unwrap_or_else(|| panic!("no seed for {}", f.name()));
            assert_eq!(
                image_forge_core::sniff(&seed.bytes),
                Some(f),
                "{}",
                f.name()
            );
        }
    }
    // BMP-in-ICO and style/use SVG seeds are real inputs, not errors
    for name in [
        "ico-bmp32",
        "ico-bmp8-two-entries",
        "svg-style-and-use",
        "gif-1x1",
    ] {
        let s = all.iter().find(|s| s.name == name).unwrap();
        let p = image_forge_core::probe(&s.bytes, &image_forge_core::Limits::default());
        assert!(p.is_ok(), "{name}: {p:?}");
        let c = image_forge_core::convert(
            &s.bytes,
            &image_forge_core::Options::default(),
            &image_forge_core::Limits::default(),
        );
        assert!(c.is_ok(), "{name}: {:?}", c.err());
    }
}

// The guards themselves must be able to fail.
#[test]
#[should_panic(expected = "peak")]
fn guard_flags_a_memory_bomb() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    guarded(
        "bomb",
        |_| drop(std::hint::black_box(vec![0u8; 400 * MIB])),
        b"x",
    );
}

#[test]
#[should_panic(expected = "panicked")]
fn guard_flags_a_panic() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    guarded("panic", |_| panic!("boom"), b"x");
}
