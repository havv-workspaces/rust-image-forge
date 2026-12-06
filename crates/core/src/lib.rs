//! Pure image conversion core (no I/O).
#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

mod error;
mod format;
mod probe;

pub use error::ForgeError;
pub use format::Format;
pub use probe::{Limits, Probe, probe, sniff};
