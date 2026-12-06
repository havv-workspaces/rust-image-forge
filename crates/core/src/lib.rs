//! Pure image conversion core (no I/O).
#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

mod color;
mod error;
mod format;
mod options;
mod pipeline;
mod probe;
mod svg;

pub use error::ForgeError;
pub use format::Format;
pub use options::Options;
pub use pipeline::{convert, encode, prepare, prepare_rgba};
pub use probe::{Limits, Probe, probe, sniff};
