//! Conversion options, deserialised from the UI's camelCase JSON.

use serde::{Deserialize, Deserializer, de::Error as _};

use crate::{Format, edit::Recipe};

/// What to produce. Every field has a default, so `{}` is a valid PNG request.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Options {
    pub target: Format,
    /// Lossy quality 1..=100 (JPEG, AVIF); out-of-range values are clamped.
    pub quality: u8,
    pub max_width: Option<u32>,
    pub max_height: Option<u32>,
    /// Colour that transparent pixels are flattened onto for targets without alpha.
    pub background: [u8; 3],
    /// Raster width for SVG input (default 1024, clamped to 1..=16384).
    pub svg_width: Option<u32>,
    /// Non-destructive edits, applied after decoding and before resizing.
    pub recipe: Option<Recipe>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            target: Format::Png,
            quality: 80,
            max_width: None,
            max_height: None,
            background: [255, 255, 255],
            svg_width: None,
            recipe: None,
        }
    }
}

/// `Format` deserialises from its `name()` (case-insensitive, `jpg`/`tif` accepted). The
/// error text is fixed so the rejected input is never echoed.
impl<'de> Deserialize<'de> for Format {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Format::from_name(&s).ok_or_else(|| D::Error::custom("unknown format name"))
    }
}
