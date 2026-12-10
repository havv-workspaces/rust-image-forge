//! Pure image conversion core (no I/O).
#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

mod color;
mod css;
mod error;
mod format;
mod matte;
mod options;
mod pipeline;
mod probe;
mod resize;
mod stitch;
mod svg;
mod target;

pub mod edit;
pub mod wide;
pub use error::ForgeError;
pub use format::Format;
/// The pixel type of `prepare`/`encode`, so callers need no `image` dependency of their own.
pub use image::RgbaImage;
pub use matte::{MAX_FEATHER, apply_mask};
pub use options::Options;
pub use pipeline::{AVIF_MAX_ENCODE_PIXELS, convert, encode, prepare, prepare_rgba};
pub use probe::{Limits, Probe, probe, sniff};
pub use stitch::{MAX_SCALE, stitch_tile};
pub use target::{MAX_TARGET_ENCODES, Targeted, encode_to_target};

/// Metadata reading and stripping (JPEG, PNG, WebP), from the shared library.
pub use shared_img_meta as img_meta;
/// Perceptual hashing, from the shared library.
pub use shared_phash as phash;
/// Tile geometry for model inference on large images, from the shared library.
pub use shared_tiles as tiles;
