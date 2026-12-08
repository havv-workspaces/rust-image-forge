//! Support code for the libFuzzer targets in `fuzz_targets/`.
//!
//! The three modules are plain Rust with no libFuzzer dependency, so they also compile
//! on stable: `crates/stats/tests/fuzz_smoke.rs` includes them with `#[path]` and runs
//! every `runs::*` function over thousands of deterministic mutations in
//! `cargo test --workspace`.
#![deny(unsafe_code)]

#[allow(unsafe_code)]
pub mod guard;
pub mod runs;
pub mod seeds;
