//! wasm-bindgen layer over `image-forge-core`.
//!
//! Every error thrown to JS is an `Error` whose `message` is a fixed code: one of
//! `ForgeError::code()` (`too_large`, `too_many_pixels`, `unknown_format`, `unsupported`,
//! `corrupt`, `encode_failed`) or `bad_options`. No decoder, serde or input-derived text
//! ever crosses the boundary. Limits are always `Limits::default()`.
#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use image_forge_core::{ForgeError, Format, Limits, Options};
use js_sys::Uint8Array;
use serde::{Serialize, Serializer};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(typescript_custom_section)]
const TS_TYPES: &str = r#"
/** Conversion options (camelCase JSON of the core `Options`). Missing fields take defaults. */
export interface Options {
  /** Output format name (`jpeg`/`jpg`, `png`, `webp`, `avif`, `gif`, `bmp`, `ico`, `tiff`/`tif`, `tga`, `qoi`, `pnm`). */
  target: string;
  /** Lossy quality 0..=255, clamped to 1..=100 (JPEG, AVIF). Default 80. */
  quality?: number;
  maxWidth?: number | null;
  maxHeight?: number | null;
  /** RGB that transparent pixels are flattened onto for targets without alpha. Default white. */
  background?: [number, number, number];
  /** Raster width for SVG input (default 1024, clamped to 1..=16384). */
  svgWidth?: number | null;
}

export interface FormatInfo {
  name: string;
  mime: string;
  extension: string;
  read: boolean;
  write: boolean;
}

export interface ProbeResult {
  format: string;
  width: number;
  height: number;
  animated: boolean;
}

export interface Prepared {
  width: number;
  height: number;
  /** Straight-alpha RGBA8 sRGB pixels, `width * height * 4` bytes. */
  rgba: Uint8Array;
}
"#;

/// Thrown when the options object does not match `Options`. Fixed: serde's text can
/// echo values from the input.
const BAD_OPTIONS: &str = "bad_options";

/// Every failure is reported as one of these fixed codes.
type Code = &'static str;

fn throw(code: Code) -> JsError {
    JsError::new(code)
}

fn options(value: JsValue) -> Result<Options, Code> {
    // serde-wasm-bindgen reads any object's own keys as struct fields, so an array would
    // silently mean "all defaults"; refuse it like every other non-object.
    if js_sys::Array::is_array(&value) {
        return Err(BAD_OPTIONS);
    }
    serde_wasm_bindgen::from_value(value).map_err(|_| BAD_OPTIONS)
}

/// Serialise a result object; plain JS objects, byte slices as `Uint8Array`.
fn to_js<T: Serialize>(value: &T) -> Result<JsValue, Code> {
    // Our own structs always serialise; a failure would be an interop bug, not bad input.
    value
        .serialize(&serde_wasm_bindgen::Serializer::new())
        .map_err(|_| ForgeError::Encode("result serialisation failed").code())
}

/// Byte buffer serialised with `serialize_bytes`, which serde-wasm-bindgen turns into a
/// `Uint8Array` with a single copy out of wasm memory (a plain `&[u8]` would become an
/// `Array` of numbers).
struct Bytes<'a>(&'a [u8]);

impl Serialize for Bytes<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_bytes(self.0)
    }
}

#[derive(Serialize)]
struct FormatInfo {
    name: &'static str,
    mime: &'static str,
    extension: &'static str,
    read: bool,
    write: bool,
}

#[derive(Serialize)]
struct ProbeResult {
    format: &'static str,
    width: u32,
    height: u32,
    animated: bool,
}

#[derive(Serialize)]
struct Prepared<'a> {
    width: u32,
    height: u32,
    rgba: Bytes<'a>,
}

fn format_list() -> Vec<FormatInfo> {
    Format::ALL
        .iter()
        .map(|&f| FormatInfo {
            name: f.name(),
            mime: f.mime(),
            extension: f.extension(),
            read: f.core_reads(),
            write: f.core_writes(),
        })
        .collect()
}

/// Every format core knows, with what core can read and write. AVIF is write-only here:
/// the browser decodes AVIF (`createImageBitmap`) and passes the pixels to `convertRgba`.
#[wasm_bindgen(unchecked_return_type = "FormatInfo[]")]
pub fn formats() -> JsValue {
    // `FormatInfo` holds only strings and bools; serialisation cannot fail, and if it
    // somehow did, an empty list is safer than a throw from a function that takes no input.
    to_js(&format_list()).unwrap_or_else(|_| js_sys::Array::new().into())
}

/// Format and size from the header only (no pixel decode).
#[wasm_bindgen(unchecked_return_type = "ProbeResult")]
pub fn probe(
    #[wasm_bindgen(unchecked_param_type = "Uint8Array")] bytes: &[u8],
) -> Result<JsValue, JsError> {
    let p = image_forge_core::probe(bytes, &Limits::default()).map_err(|e| throw(e.code()))?;
    to_js(&ProbeResult {
        format: p.format.name(),
        width: p.width,
        height: p.height,
        animated: p.animated,
    })
    .map_err(throw)
}

/// Decode, orient, colour-manage, resize and encode to `options.target`.
#[wasm_bindgen]
pub fn convert(
    #[wasm_bindgen(unchecked_param_type = "Uint8Array")] bytes: &[u8],
    #[wasm_bindgen(unchecked_param_type = "Options")] options: JsValue,
) -> Result<Vec<u8>, JsError> {
    let opts = self::options(options).map_err(throw)?;
    image_forge_core::convert(bytes, &opts, &Limits::default()).map_err(|e| throw(e.code()))
}

/// Decode, orient, colour-manage and resize, returning RGBA8 pixels (for encoders the
/// browser provides, such as lossy WebP through `OffscreenCanvas`).
#[wasm_bindgen(unchecked_return_type = "Prepared")]
pub fn prepare(
    #[wasm_bindgen(unchecked_param_type = "Uint8Array")] bytes: &[u8],
    #[wasm_bindgen(unchecked_param_type = "Options")] options: JsValue,
) -> Result<JsValue, JsError> {
    let opts = self::options(options).map_err(throw)?;
    let img =
        image_forge_core::prepare(bytes, &opts, &Limits::default()).map_err(|e| throw(e.code()))?;
    to_js(&Prepared {
        width: img.width(),
        height: img.height(),
        rgba: Bytes(img.as_raw()),
    })
    .map_err(throw)
}

/// Check browser-decoded pixels before anything is copied into wasm memory: the pixel
/// count against the limit (`too_many_pixels`), then the buffer length against
/// `width * height * 4` (`corrupt`). Returns the byte length.
fn rgba_len(len: u64, width: u32, height: u32, limits: &Limits) -> Result<usize, Code> {
    if width == 0 || height == 0 {
        return Err(ForgeError::Corrupt("image has a zero dimension").code());
    }
    let pixels = u64::from(width) * u64::from(height); // < 2^64: no overflow
    if pixels > limits.max_pixels {
        return Err(ForgeError::TooManyPixels { pixels }.code());
    }
    let mismatch = ForgeError::Corrupt("rgba buffer size mismatch").code();
    let expected = pixels.checked_mul(4).ok_or(mismatch)?;
    if len != expected {
        return Err(mismatch);
    }
    // Over the wasm32 address space: refuse rather than attempt the allocation.
    usize::try_from(expected).map_err(|_| ForgeError::TooLarge { bytes: expected }.code())
}

/// Copy a validated JS buffer into wasm memory. An allocation failure is reported as
/// `too_large` instead of aborting the module.
fn copy_in(src: &Uint8Array, len: usize) -> Result<Vec<u8>, Code> {
    let mut buf = Vec::new();
    buf.try_reserve_exact(len)
        .map_err(|_| ForgeError::TooLarge { bytes: len as u64 }.code())?;
    buf.resize(len, 0);
    src.copy_to(&mut buf);
    Ok(buf)
}

/// Encode pixels the browser decoded (AVIF input). `rgba` is straight-alpha RGBA8,
/// `width * height * 4` bytes (an `ImageData.data` `Uint8ClampedArray` also works).
#[wasm_bindgen(js_name = convertRgba)]
pub fn convert_rgba(
    rgba: &Uint8Array,
    width: u32,
    height: u32,
    #[wasm_bindgen(unchecked_param_type = "Options")] options: JsValue,
) -> Result<Vec<u8>, JsError> {
    let opts = self::options(options).map_err(throw)?;
    let limits = Limits::default();
    let len = rgba_len(u64::from(rgba.length()), width, height, &limits).map_err(throw)?;
    let pixels = copy_in(rgba, len).map_err(throw)?;
    let img = image_forge_core::prepare_rgba(pixels, width, height, &opts, &limits)
        .map_err(|e| throw(e.code()))?;
    image_forge_core::encode(&img, &opts).map_err(|e| throw(e.code()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIM: Limits = Limits {
        max_bytes: 52_428_800,
        max_pixels: 50_000_000,
    };

    #[test]
    fn rgba_len_checks_pixels_before_length() {
        assert_eq!(rgba_len(64, 4, 4, &LIM), Ok(64));
        assert_eq!(rgba_len(63, 4, 4, &LIM), Err("corrupt"));
        assert_eq!(rgba_len(65, 4, 4, &LIM), Err("corrupt"));
        assert_eq!(rgba_len(0, 0, 4, &LIM), Err("corrupt"));
        assert_eq!(rgba_len(0, 4, 0, &LIM), Err("corrupt"));
        assert_eq!(rgba_len(16, 100_000, 100_000, &LIM), Err("too_many_pixels"));
        assert_eq!(
            rgba_len(16, u32::MAX, u32::MAX, &LIM),
            Err("too_many_pixels")
        );
        assert_eq!(rgba_len(200_000_000, 50_000_000, 1, &LIM), Ok(200_000_000));
        assert_eq!(rgba_len(16, 50_000_001, 1, &LIM), Err("too_many_pixels"));
        // A limit that lets the byte count overflow u64 is still refused, never wrapped.
        let open = Limits {
            max_bytes: u64::MAX,
            max_pixels: u64::MAX,
        };
        assert_eq!(rgba_len(0, u32::MAX, u32::MAX, &open), Err("corrupt"));
    }

    #[test]
    fn formats_match_core() {
        let list = format_list();
        assert_eq!(list.len(), Format::ALL.len());
        let jpeg = list.iter().find(|f| f.name == "jpeg");
        assert!(jpeg.is_some_and(|f| f.write && f.read && f.extension == "jpg"));
    }

    #[test]
    fn codes_are_the_ui_contract() {
        assert_eq!(BAD_OPTIONS, "bad_options");
        assert_eq!(ForgeError::Encode("x").code(), "encode_failed");
    }
}
