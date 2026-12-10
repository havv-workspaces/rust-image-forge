//! wasm-bindgen layer over `image-forge-core`.
//!
//! Every error thrown to JS is an `Error` whose `message` is a fixed code: one of
//! `ForgeError::code()` (`too_large`, `too_many_pixels`, `unknown_format`, `unsupported`,
//! `corrupt`, `encode_failed`) or `bad_options`. No decoder, serde or input-derived text
//! ever crosses the boundary. Limits are always `Limits::default()`.
#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use image_forge_core::edit::{MAX_CURVE_POINTS, Recipe, Rect};
use image_forge_core::{ForgeError, Format, Limits, Options};
use js_sys::{Array, ArrayBuffer, JsString, Object, Reflect, Uint8Array, Uint8ClampedArray};
use serde::{Serialize, Serializer};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(typescript_custom_section)]
const TS_TYPES: &str = r#"
/** Conversion options (camelCase JSON of the core `Options`): a plain object with a string `target`; other missing fields take defaults. */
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
  /** Non-destructive edits, applied after decoding and before resizing. */
  recipe?: Recipe | null;
}

/** An edit recipe (see the web app's `Recipe`): geometry in source pixels, tone values clamped to their ranges. */
export interface Recipe {
  v?: number;
  crop?: { x: number; y: number; w: number; h: number } | null;
  /** Clockwise degrees: 0, 90, 180, 270 (anything else is 0). */
  rotate?: number;
  flipH?: boolean;
  flipV?: boolean;
  /** -3..=3 EV. */
  exposure?: number;
  /** -1..=1. */
  contrast?: number;
  /** -1..=1. */
  saturation?: number;
  /** -1..=1, positive is warmer. */
  temperature?: number;
  /** Tone curve points `[input, output]` in 0..=1, at most 16. */
  curve?: [number, number][];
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

export interface Inspection {
  format: "jpeg" | "png" | "webp";
  hasExif: boolean;
  hasGps: boolean;
  /** Decimal degrees, when the file carries a readable position. */
  gps?: { lat: number; lon: number };
  camera?: string;
  /** DateTimeOriginal as the camera wrote it. */
  takenAt?: string;
  software?: string;
  orientation?: number;
  hasXmp: boolean;
  hasIptc: boolean;
  hasIcc: boolean;
  /** Content Credentials (C2PA) manifest store present in the file. */
  c2pa: { present: boolean; bytes: number };
}

export interface TargetResult {
  bytes: Uint8Array;
  /** JPEG quality (1..=100) that was used. */
  quality: number;
  /** False when even quality 1 is over the budget: `bytes` is then the smallest result. */
  reached: boolean;
}

export interface Prepared {
  width: number;
  height: number;
  /** Straight-alpha RGBA8 sRGB pixels, `width * height * 4` bytes. */
  rgba: Uint8Array;
}
"#;

/// Thrown when the options object does not match `Options`. Fixed: serde's text, and
/// anything a getter throws, can echo values from the input.
const BAD_OPTIONS: &str = "bad_options";

/// Longest accepted `target` string (UTF-16 units); format names are a few characters.
const MAX_TARGET_LEN: u32 = 64;

/// Every failure is reported as one of these fixed codes.
type Code = &'static str;

fn throw(code: Code) -> JsError {
    JsError::new(code)
}

fn corrupt(what: &'static str) -> Code {
    ForgeError::Corrupt(what).code()
}

/// Read `options` into core `Options` without ever running serde on the caller's object.
///
/// The value must be a plain object (prototype `Object.prototype` or `null`) with a string
/// `target`. Only the known keys are read, each through `Reflect.get` (a throwing getter or
/// proxy trap is caught), type-checked, and copied into a fresh object that serde then
/// deserialises (integer and range checks). Every failure is `bad_options`.
fn options(value: &JsValue) -> Result<Options, Code> {
    let bad = |_| BAD_OPTIONS;
    if !value.is_object() {
        return Err(BAD_OPTIONS);
    }
    let clean = Object::new();
    let plain = Reflect::get_prototype_of(&clean).map_err(bad)?;
    let proto = Reflect::get_prototype_of(value).map_err(bad)?;
    if !(proto.is_null() || JsValue::from(proto) == JsValue::from(plain)) {
        return Err(BAD_OPTIONS);
    }
    let get = |key: &str| Reflect::get(value, &JsValue::from_str(key)).map_err(bad);
    let set = |key: &str, v: &JsValue| {
        Reflect::set(&clean, &JsValue::from_str(key), v)
            .map_err(bad)
            .map(drop)
    };

    let target = get("target")?;
    let short = target
        .dyn_ref::<JsString>()
        .is_some_and(|s| s.length() <= MAX_TARGET_LEN);
    if !short {
        return Err(BAD_OPTIONS);
    }
    set("target", &target)?;

    for key in ["quality", "maxWidth", "maxHeight", "svgWidth"] {
        let v = get(key)?;
        if v.is_undefined() {
            continue;
        }
        if !(v.is_null() || v.as_f64().is_some()) {
            return Err(BAD_OPTIONS);
        }
        set(key, &v)?;
    }

    let background = get("background")?;
    if !background.is_undefined() {
        if !background.is_object() {
            return Err(BAD_OPTIONS);
        }
        let array_proto = Reflect::get_prototype_of(&Array::new()).map_err(bad)?;
        let proto = Reflect::get_prototype_of(&background).map_err(bad)?;
        if JsValue::from(proto) != JsValue::from(array_proto) {
            return Err(BAD_OPTIONS);
        }
        let item = |key: &JsValue| Reflect::get(&background, key).map_err(bad);
        if item(&JsValue::from_str("length"))?.as_f64() != Some(3.0) {
            return Err(BAD_OPTIONS);
        }
        let rgb = Array::new();
        for i in 0..3u32 {
            let c = item(&JsValue::from(i))?;
            if c.as_f64().is_none() {
                return Err(BAD_OPTIONS);
            }
            rgb.push(&c);
        }
        set("background", &rgb)?;
    }

    let mut opts: Options =
        serde_wasm_bindgen::from_value(clean.into()).map_err(|_| BAD_OPTIONS)?;
    opts.recipe = recipe(&get("recipe")?)?;
    Ok(opts)
}

/// A plain object (prototype `Object.prototype` or `null`), or `BAD_OPTIONS`.
fn plain_object(value: &JsValue) -> Result<(), Code> {
    let bad = |_| BAD_OPTIONS;
    if !value.is_object() {
        return Err(BAD_OPTIONS);
    }
    let plain = Reflect::get_prototype_of(&Object::new()).map_err(bad)?;
    let proto = Reflect::get_prototype_of(value).map_err(bad)?;
    if proto.is_null() || JsValue::from(proto) == JsValue::from(plain) {
        Ok(())
    } else {
        Err(BAD_OPTIONS)
    }
}

/// Read the edit recipe field by field (no serde on the caller's object, like `options`). Absent or null means no
/// edits. Numbers must be numbers (core clamps their range), `crop` coordinates must be integers in `0..=u32::MAX`,
/// and `curve` at most `MAX_CURVE_POINTS` pairs. Every violation is `bad_options`.
fn recipe(value: &JsValue) -> Result<Option<Recipe>, Code> {
    let bad = |_| BAD_OPTIONS;
    if value.is_undefined() || value.is_null() {
        return Ok(None);
    }
    plain_object(value)?;
    let get = |obj: &JsValue, key: &str| Reflect::get(obj, &JsValue::from_str(key)).map_err(bad);
    let number = |obj: &JsValue, key: &str| -> Result<Option<f64>, Code> {
        let v = get(obj, key)?;
        if v.is_undefined() || v.is_null() {
            return Ok(None);
        }
        v.as_f64().map(Some).ok_or(BAD_OPTIONS)
    };
    let flag = |obj: &JsValue, key: &str| -> Result<bool, Code> {
        let v = get(obj, key)?;
        if v.is_undefined() || v.is_null() {
            return Ok(false);
        }
        v.as_bool().ok_or(BAD_OPTIONS)
    };
    let int = |f: f64| -> Result<u32, Code> {
        if f.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&f) {
            Ok(f as u32)
        } else {
            Err(BAD_OPTIONS)
        }
    };

    let mut r = Recipe::default();
    if let Some(v) = number(value, "v")? {
        // a version this build does not know is still a number: keep the default rather than fail
        r.v = if (0.0..=255.0).contains(&v) {
            v as u8
        } else {
            r.v
        };
    }
    if let Some(v) = number(value, "rotate")? {
        // quarter turns only: -90 is 270, anything that is not a multiple of 90 degrees is no rotation
        let turns = v.rem_euclid(360.0);
        r.rotate = if v.is_finite() && turns % 90.0 == 0.0 {
            turns as u16
        } else {
            0
        };
    }
    r.flip_h = flag(value, "flipH")?;
    r.flip_v = flag(value, "flipV")?;
    for (key, slot) in [
        ("exposure", &mut r.exposure),
        ("contrast", &mut r.contrast),
        ("saturation", &mut r.saturation),
        ("temperature", &mut r.temperature),
    ] {
        if let Some(v) = number(value, key)? {
            *slot = v as f32;
        }
    }
    let crop = get(value, "crop")?;
    if !(crop.is_undefined() || crop.is_null()) {
        plain_object(&crop)?;
        let side =
            |key: &str| -> Result<u32, Code> { int(number(&crop, key)?.ok_or(BAD_OPTIONS)?) };
        r.crop = Some(Rect {
            x: side("x")?,
            y: side("y")?,
            w: side("w")?,
            h: side("h")?,
        });
    }
    let curve = get(value, "curve")?;
    if !(curve.is_undefined() || curve.is_null()) {
        let array_proto = Reflect::get_prototype_of(&Array::new()).map_err(bad)?;
        let is_array = |v: &JsValue| -> Result<bool, Code> {
            let proto = Reflect::get_prototype_of(v).map_err(bad)?;
            Ok(v.is_object() && JsValue::from(proto) == JsValue::from(array_proto.clone()))
        };
        if !is_array(&curve)? {
            return Err(BAD_OPTIONS);
        }
        let len = get(&curve, "length")?.as_f64().ok_or(BAD_OPTIONS)?;
        if !(0.0..=MAX_CURVE_POINTS as f64).contains(&len) {
            return Err(BAD_OPTIONS);
        }
        for i in 0..len as u32 {
            let pair = Reflect::get(&curve, &JsValue::from(i)).map_err(bad)?;
            if !is_array(&pair)? || get(&pair, "length")?.as_f64() != Some(2.0) {
                return Err(BAD_OPTIONS);
            }
            let at = |j: u32| -> Result<f32, Code> {
                Reflect::get(&pair, &JsValue::from(j))
                    .map_err(bad)?
                    .as_f64()
                    .map(|f| f as f32)
                    .ok_or(BAD_OPTIONS)
            };
            r.curve.push((at(0)?, at(1)?));
        }
    }
    Ok(Some(r))
}

/// A real `Uint8Array`, or a `Uint8ClampedArray` (what `ImageData.data` is). Anything
/// else, including objects that only look like one, is `corrupt`.
fn byte_array(value: &JsValue) -> Result<Uint8Array, Code> {
    // `isView` checks the internal slot first, so `instanceof` (which wasm-bindgen wraps in
    // try/catch) only ever runs on genuine typed arrays.
    let bytes = ArrayBuffer::is_view(value)
        && (value.is_instance_of::<Uint8Array>() || value.is_instance_of::<Uint8ClampedArray>());
    if !bytes {
        return Err(corrupt("input is not a byte array"));
    }
    Ok(value.clone().unchecked_into())
}

/// Copy exactly `len` bytes of `src` into wasm memory, `len` having been read once and
/// validated by the caller. The copy goes through a fresh `subarray`, whose length is the
/// real one even if `src` reports a different `length`; a mismatch is `corrupt`, never the
/// length assertion inside `copy_to`. An allocation failure is `too_large`, not an abort.
fn copy_in(src: &Uint8Array, len: u32) -> Result<Vec<u8>, Code> {
    let view = src.subarray(0, len);
    if view.length() != len {
        return Err(corrupt("byte array length changed"));
    }
    let too_large = ForgeError::TooLarge {
        bytes: u64::from(len),
    }
    .code();
    let n = usize::try_from(len).map_err(|_| too_large)?;
    let mut buf = Vec::new();
    buf.try_reserve_exact(n).map_err(|_| too_large)?;
    buf.resize(n, 0);
    view.copy_to(&mut buf);
    Ok(buf)
}

/// Image bytes from JS: the length is checked against `max_bytes` BEFORE anything is
/// copied into wasm memory, so an oversized file costs no wasm memory at all.
fn read_input(value: &JsValue, limits: &Limits) -> Result<Vec<u8>, Code> {
    let src = byte_array(value)?;
    let len = src.length();
    if u64::from(len) > limits.max_bytes {
        return Err(ForgeError::TooLarge {
            bytes: u64::from(len),
        }
        .code());
    }
    copy_in(&src, len)
}

/// A JS number that is an integer in `0..=u32::MAX`; anything else (NaN, infinities,
/// negatives, fractions, strings, BigInt) is `corrupt` rather than `>>> 0`-coerced.
fn dimension(value: &JsValue) -> Result<u32, Code> {
    dimension_from(value.as_f64())
}

fn dimension_from(n: Option<f64>) -> Result<u32, Code> {
    match n {
        Some(f) if f.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&f) => Ok(f as u32),
        _ => Err(corrupt("image dimension is not a valid integer")),
    }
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
#[serde(rename_all = "camelCase")]
struct InspectionJs {
    format: &'static str,
    has_exif: bool,
    has_gps: bool,
    gps: Option<GpsJs>,
    camera: Option<String>,
    taken_at: Option<String>,
    software: Option<String>,
    orientation: Option<u16>,
    has_xmp: bool,
    has_iptc: bool,
    has_icc: bool,
    c2pa: C2paJs,
}

#[derive(Serialize)]
struct GpsJs {
    lat: f64,
    lon: f64,
}

#[derive(Serialize)]
struct C2paJs {
    present: bool,
    bytes: usize,
}

#[derive(Serialize)]
struct TargetResult<'a> {
    bytes: Bytes<'a>,
    quality: u8,
    reached: bool,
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
/// the browser decodes AVIF (`createImageBitmap`) and passes the pixels to `convertRgba`. AVIF *output* is not in
/// this package (built without the encoder): it is `encodeAvif` of the `image-forge-avif` package.
#[wasm_bindgen(unchecked_return_type = "FormatInfo[]")]
pub fn formats() -> JsValue {
    // `FormatInfo` holds only strings and bools; serialisation cannot fail, and if it
    // somehow did, an empty list is safer than a throw from a function that takes no input.
    to_js(&format_list()).unwrap_or_else(|_| Array::new().into())
}

/// Format and size from the header only (no pixel decode).
#[wasm_bindgen(unchecked_return_type = "ProbeResult")]
pub fn probe(
    #[wasm_bindgen(unchecked_param_type = "Uint8Array")] bytes: &JsValue,
) -> Result<JsValue, JsError> {
    let limits = Limits::default();
    let bytes = read_input(bytes, &limits).map_err(throw)?;
    let p = image_forge_core::probe(&bytes, &limits).map_err(|e| throw(e.code()))?;
    to_js(&ProbeResult {
        format: p.format.name(),
        width: p.width,
        height: p.height,
        animated: p.animated,
    })
    .map_err(throw)
}

fn meta_error(e: image_forge_core::img_meta::MetaError) -> Code {
    match e {
        image_forge_core::img_meta::MetaError::Unknown => ForgeError::UnknownFormat.code(),
        image_forge_core::img_meta::MetaError::Corrupt => corrupt("metadata container is damaged"),
    }
}

/// What a JPEG, PNG or WebP declares about itself: EXIF (position, camera, time, software, orientation),
/// XMP, IPTC, ICC and Content Credentials presence. Header parsing only; no pixel decode.
#[wasm_bindgen(unchecked_return_type = "Inspection")]
pub fn inspect(
    #[wasm_bindgen(unchecked_param_type = "Uint8Array")] bytes: &JsValue,
) -> Result<JsValue, JsError> {
    use image_forge_core::img_meta::{C2paPresence, Format as MetaFormat};
    let limits = Limits::default();
    let bytes = read_input(bytes, &limits).map_err(throw)?;
    let i = image_forge_core::img_meta::inspect(&bytes).map_err(|e| throw(meta_error(e)))?;
    to_js(&InspectionJs {
        format: match i.format {
            MetaFormat::Jpeg => "jpeg",
            MetaFormat::Png => "png",
            MetaFormat::WebP => "webp",
        },
        has_exif: i.has_exif,
        has_gps: i.has_gps,
        gps: i.gps.map(|(lat, lon)| GpsJs { lat, lon }),
        camera: i.camera,
        taken_at: i.taken_at,
        software: i.software,
        orientation: i.orientation,
        has_xmp: i.has_xmp,
        has_iptc: i.has_iptc,
        has_icc: i.has_icc,
        c2pa: match i.c2pa {
            C2paPresence::None => C2paJs {
                present: false,
                bytes: 0,
            },
            C2paPresence::Present { bytes } => C2paJs {
                present: true,
                bytes,
            },
        },
    })
    .map_err(throw)
}

/// The same file without personal metadata (EXIF, XMP, IPTC, comments, Content Credentials, trailing data);
/// pixels are untouched and the EXIF orientation is kept. `keepIcc` keeps the colour profile.
#[wasm_bindgen(js_name = stripMetadata)]
pub fn strip_metadata(
    #[wasm_bindgen(unchecked_param_type = "Uint8Array")] bytes: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "boolean")] keep_icc: &JsValue,
) -> Result<Vec<u8>, JsError> {
    let keep_icc = keep_icc.as_bool().ok_or(BAD_OPTIONS).map_err(throw)?;
    let limits = Limits::default();
    let bytes = read_input(bytes, &limits).map_err(throw)?;
    image_forge_core::img_meta::strip(&bytes, keep_icc).map_err(|e| throw(meta_error(e)))
}

/// Difference hash (16 hex digits) of straight-alpha RGBA8 pixels, for finding duplicates: two images are
/// likely the same when the Hamming distance of their hashes is at most 6.
#[wasm_bindgen(js_name = dhashRgba)]
pub fn dhash_rgba(
    #[wasm_bindgen(unchecked_param_type = "Uint8Array")] rgba: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "number")] width: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "number")] height: &JsValue,
) -> Result<String, JsError> {
    let limits = Limits::default();
    let src = byte_array(rgba).map_err(throw)?;
    let (width, height) = (
        dimension(width).map_err(throw)?,
        dimension(height).map_err(throw)?,
    );
    let len = src.length(); // read once
    rgba_len(u64::from(len), width, height, &limits).map_err(throw)?;
    let pixels = copy_in(&src, len).map_err(throw)?;
    let hash = image_forge_core::phash::dhash_rgba(&pixels, width, height)
        .ok_or_else(|| throw(corrupt("rgba buffer size mismatch")))?;
    Ok(format!("{hash:016x}"))
}

/// JPEG output at the highest quality whose size is at most `targetBytes` (`options.quality` is ignored; at
/// most 8 encodes). Only the `jpeg` target is supported here: WebP's lossy encoder is the browser's.
#[wasm_bindgen(js_name = convertToTarget, unchecked_return_type = "TargetResult")]
pub fn convert_to_target(
    #[wasm_bindgen(unchecked_param_type = "Uint8Array")] bytes: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "Options")] options: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "number")] target_bytes: &JsValue,
) -> Result<JsValue, JsError> {
    let opts = self::options(options).map_err(throw)?;
    // refuse before any decoding: only JPEG has a quality search in the core
    if opts.target != Format::Jpeg {
        return Err(throw(
            ForgeError::Unsupported {
                format: opts.target,
                write: true,
            }
            .code(),
        ));
    }
    let budget = match target_bytes.as_f64() {
        Some(f) if f.fract() == 0.0 && (1.0..=f64::from(u32::MAX)).contains(&f) => f as usize,
        _ => return Err(throw(BAD_OPTIONS)),
    };
    let limits = Limits::default();
    let bytes = read_input(bytes, &limits).map_err(throw)?;
    let img = image_forge_core::prepare(&bytes, &opts, &limits).map_err(|e| throw(e.code()))?;
    drop(bytes);
    let t = image_forge_core::encode_to_target(&img, &opts, budget).map_err(|e| throw(e.code()))?;
    to_js(&TargetResult {
        bytes: Bytes(&t.bytes),
        quality: t.quality,
        reached: t.reached,
    })
    .map_err(throw)
}

/// Decode, orient, colour-manage, resize and encode to `options.target`.
#[wasm_bindgen]
pub fn convert(
    #[wasm_bindgen(unchecked_param_type = "Uint8Array")] bytes: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "Options")] options: &JsValue,
) -> Result<Vec<u8>, JsError> {
    let opts = self::options(options).map_err(throw)?;
    let limits = Limits::default();
    let bytes = read_input(bytes, &limits).map_err(throw)?;
    image_forge_core::convert(&bytes, &opts, &limits).map_err(|e| throw(e.code()))
}

/// Decode, orient, colour-manage and resize, returning RGBA8 pixels (for encoders the
/// browser provides, such as lossy WebP through `OffscreenCanvas`).
#[wasm_bindgen(unchecked_return_type = "Prepared")]
pub fn prepare(
    #[wasm_bindgen(unchecked_param_type = "Uint8Array")] bytes: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "Options")] options: &JsValue,
) -> Result<JsValue, JsError> {
    let opts = self::options(options).map_err(throw)?;
    let limits = Limits::default();
    let bytes = read_input(bytes, &limits).map_err(throw)?;
    let img = image_forge_core::prepare(&bytes, &opts, &limits).map_err(|e| throw(e.code()))?;
    drop(bytes);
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
        return Err(corrupt("image has a zero dimension"));
    }
    let pixels = u64::from(width) * u64::from(height); // < 2^64: no overflow
    if pixels > limits.max_pixels {
        return Err(ForgeError::TooManyPixels { pixels }.code());
    }
    let mismatch = corrupt("rgba buffer size mismatch");
    let expected = pixels.checked_mul(4).ok_or(mismatch)?;
    if len != expected {
        return Err(mismatch);
    }
    // Over the wasm32 address space: refuse rather than attempt the allocation.
    usize::try_from(expected).map_err(|_| ForgeError::TooLarge { bytes: expected }.code())
}

/// The edit recipe on browser pixels, exactly as the export applies it (the reference the GPU preview is checked
/// against). `recipe` as in `Options.recipe`; the result may have other dimensions (crop, quarter turns).
#[wasm_bindgen(js_name = applyRecipePreview, unchecked_return_type = "Prepared")]
pub fn apply_recipe_preview(
    #[wasm_bindgen(unchecked_param_type = "Uint8Array")] rgba: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "number")] width: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "number")] height: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "Recipe")] recipe_value: &JsValue,
) -> Result<JsValue, JsError> {
    let r = recipe(recipe_value).map_err(throw)?.unwrap_or_default();
    let limits = Limits::default();
    let src = byte_array(rgba).map_err(throw)?;
    let (w, h) = (
        dimension(width).map_err(throw)?,
        dimension(height).map_err(throw)?,
    );
    let len = src.length();
    rgba_len(u64::from(len), w, h, &limits).map_err(throw)?;
    let pixels = copy_in(&src, len).map_err(throw)?;
    let img = image_forge_core::RgbaImage::from_raw(w, h, pixels)
        .ok_or_else(|| throw(corrupt("rgba buffer size mismatch")))?;
    let out = image_forge_core::edit::apply_rgba8(img, &r);
    to_js(&Prepared {
        width: out.width(),
        height: out.height(),
        rgba: Bytes(out.as_raw()),
    })
    .map_err(throw)
}

/// The recipe's tone curve sampled at `n` (2..=65536) points as a `Float32Array`, for the GPU lookup table.
#[wasm_bindgen(js_name = curveLut)]
pub fn curve_lut(
    #[wasm_bindgen(unchecked_param_type = "Recipe")] recipe_value: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "number")] n: &JsValue,
) -> Result<Vec<f32>, JsError> {
    let r = recipe(recipe_value).map_err(throw)?.unwrap_or_default();
    let n = dimension(n).map_err(throw)?;
    Ok(r.curve_lut(n as usize))
}

/// Encode pixels the browser decoded (AVIF input). `rgba` is straight-alpha RGBA8,
/// `width * height * 4` bytes (an `ImageData.data` `Uint8ClampedArray` also works).
#[wasm_bindgen(js_name = convertRgba)]
pub fn convert_rgba(
    #[wasm_bindgen(unchecked_param_type = "Uint8Array")] rgba: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "number")] width: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "number")] height: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "Options")] options: &JsValue,
) -> Result<Vec<u8>, JsError> {
    let opts = self::options(options).map_err(throw)?;
    let img = prepared_rgba(rgba, width, height, &opts)?;
    image_forge_core::encode(&img, &opts).map_err(|e| throw(e.code()))
}

/// Validate and copy browser-decoded pixels, then orient/resize/flatten them like any other input.
fn prepared_rgba(
    rgba: &JsValue,
    width: &JsValue,
    height: &JsValue,
    opts: &Options,
) -> Result<image_forge_core::RgbaImage, JsError> {
    let limits = Limits::default();
    let src = byte_array(rgba).map_err(throw)?;
    let (width, height) = (
        dimension(width).map_err(throw)?,
        dimension(height).map_err(throw)?,
    );
    let len = src.length(); // read once
    rgba_len(u64::from(len), width, height, &limits).map_err(throw)?;
    let pixels = copy_in(&src, len).map_err(throw)?;
    image_forge_core::prepare_rgba(pixels, width, height, opts, &limits)
        .map_err(|e| throw(e.code()))
}

/// Like `prepare`, for pixels the browser decoded (AVIF input): applies the resize box, so the result can go to
/// an encoder that lives elsewhere (the AVIF package).
#[wasm_bindgen(js_name = prepareRgba, unchecked_return_type = "Prepared")]
pub fn prepare_rgba(
    #[wasm_bindgen(unchecked_param_type = "Uint8Array")] rgba: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "number")] width: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "number")] height: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "Options")] options: &JsValue,
) -> Result<JsValue, JsError> {
    let opts = self::options(options).map_err(throw)?;
    let img = prepared_rgba(rgba, width, height, &opts)?;
    to_js(&Prepared {
        width: img.width(),
        height: img.height(),
        rgba: Bytes(img.as_raw()),
    })
    .map_err(throw)
}

// ---- on-device AI helpers: cut-out masks, tile plans, stitching ----

#[wasm_bindgen(typescript_custom_section)]
const TS_AI_TYPES: &str = r#"
/** One tile of a plan: the core region and the padding read around it on sides that have a neighbour. */
export interface TileSpec {
  x: number;
  y: number;
  w: number;
  h: number;
  padL: number;
  padT: number;
  padR: number;
  padB: number;
}
"#;

/// A tile object from JS, field by field: a plain object whose eight fields are integers in `0..=u32::MAX`.
fn tile_spec(value: &JsValue) -> Result<image_forge_core::tiles::Tile, Code> {
    plain_object(value).map_err(|_| corrupt("tile is not a plain object"))?;
    let field = |key: &str| -> Result<u32, Code> {
        let v = Reflect::get(value, &JsValue::from_str(key))
            .map_err(|_| corrupt("tile field unreadable"))?;
        dimension(&v)
    };
    Ok(image_forge_core::tiles::Tile {
        x: field("x")?,
        y: field("y")?,
        w: field("w")?,
        h: field("h")?,
        pad_l: field("padL")?,
        pad_t: field("padT")?,
        pad_r: field("padR")?,
        pad_b: field("padB")?,
    })
}

/// Alpha of straight RGBA8 pixels multiplied by an 8-bit `mask` (`maskW x maskH`, 255 = keep) that is upsampled
/// bilinearly to the image size and softened by a box blur of `feather` pixels (0 = none, at most 64). Colour is
/// never touched. Sizes are checked before anything is copied into wasm memory.
#[wasm_bindgen(js_name = applyMask)]
pub fn apply_mask(
    #[wasm_bindgen(unchecked_param_type = "Uint8Array")] rgba: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "number")] width: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "number")] height: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "Uint8Array")] mask: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "number")] mask_w: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "number")] mask_h: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "number")] feather: &JsValue,
) -> Result<Vec<u8>, JsError> {
    let limits = Limits::default();
    let src = byte_array(rgba).map_err(throw)?;
    let mask_src = byte_array(mask).map_err(throw)?;
    let (w, h, mw, mh, feather) = (
        dimension(width).map_err(throw)?,
        dimension(height).map_err(throw)?,
        dimension(mask_w).map_err(throw)?,
        dimension(mask_h).map_err(throw)?,
        dimension(feather).map_err(throw)?,
    );
    let (len, mask_len) = (src.length(), mask_src.length()); // read once
    rgba_len(u64::from(len), w, h, &limits).map_err(throw)?;
    // the mask is an 8-bit plane: its own size is bounded like an image's, and it must match its declared size
    let mask_pixels = u64::from(mw) * u64::from(mh);
    if mask_pixels > limits.max_pixels {
        return Err(throw(
            ForgeError::TooManyPixels {
                pixels: mask_pixels,
            }
            .code(),
        ));
    }
    if mask_pixels == 0 || u64::from(mask_len) != mask_pixels {
        return Err(throw(corrupt("mask length mismatch")));
    }
    let pixels = copy_in(&src, len).map_err(throw)?;
    let mask_bytes = copy_in(&mask_src, mask_len).map_err(throw)?;
    image_forge_core::apply_mask(&pixels, w, h, &mask_bytes, mw, mh, feather)
        .map_err(|e| throw(e.code()))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TileOut {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    pad_l: u32,
    pad_t: u32,
    pad_r: u32,
    pad_b: u32,
}

/// Row-major tiles of at most `tile x tile` core pixels (`tile` is raised to 16) with `overlap` pixels of padding
/// on sides that have a neighbour; the cores cover the image exactly once.
#[wasm_bindgen(js_name = tilePlan, unchecked_return_type = "TileSpec[]")]
pub fn tile_plan(
    #[wasm_bindgen(unchecked_param_type = "number")] width: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "number")] height: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "number")] tile: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "number")] overlap: &JsValue,
) -> Result<JsValue, JsError> {
    let (w, h, tile, overlap) = (
        dimension(width).map_err(throw)?,
        dimension(height).map_err(throw)?,
        dimension(tile).map_err(throw)?,
        dimension(overlap).map_err(throw)?,
    );
    let pixels = u64::from(w) * u64::from(h);
    if pixels > Limits::default().max_pixels {
        return Err(throw(ForgeError::TooManyPixels { pixels }.code()));
    }
    let tiles: Vec<TileOut> = image_forge_core::tiles::plan(w, h, tile, overlap)
        .into_iter()
        .map(|t| TileOut {
            x: t.x,
            y: t.y,
            w: t.w,
            h: t.h,
            pad_l: t.pad_l,
            pad_t: t.pad_t,
            pad_r: t.pad_r,
            pad_b: t.pad_b,
        })
        .collect();
    to_js(&tiles).map_err(throw)
}

/// Collects the outputs of a per-tile model (upscaling) into one image that lives in wasm memory: only the tiles
/// cross the boundary, never the whole destination. Each tile's output is the model result for the padded tile at
/// `srcScale`; the core is cropped out and, when `srcScale` is a multiple of `dstScale`, averaged down to it.
#[wasm_bindgen]
pub struct Stitcher {
    dst: Vec<u8>,
    width: u32,
    height: u32,
    src_scale: u32,
    dst_scale: u32,
}

#[wasm_bindgen]
impl Stitcher {
    #[wasm_bindgen(constructor)]
    pub fn new(
        #[wasm_bindgen(unchecked_param_type = "number")] width: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] height: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] src_scale: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] dst_scale: &JsValue,
    ) -> Result<Stitcher, JsError> {
        let (width, height, src_scale, dst_scale) = (
            dimension(width).map_err(throw)?,
            dimension(height).map_err(throw)?,
            dimension(src_scale).map_err(throw)?,
            dimension(dst_scale).map_err(throw)?,
        );
        if width == 0 || height == 0 {
            return Err(throw(corrupt("image has a zero dimension")));
        }
        if src_scale == 0
            || dst_scale == 0
            || src_scale > image_forge_core::MAX_SCALE
            || src_scale < dst_scale
            || !src_scale.is_multiple_of(dst_scale)
        {
            return Err(throw(corrupt("scales must divide")));
        }
        let pixels = u64::from(width) * u64::from(height);
        if pixels > Limits::default().max_pixels {
            return Err(throw(ForgeError::TooManyPixels { pixels }.code()));
        }
        let bytes = usize::try_from(pixels * 4)
            .map_err(|_| throw(ForgeError::TooLarge { bytes: pixels * 4 }.code()))?;
        let mut dst = Vec::new();
        dst.try_reserve_exact(bytes)
            .map_err(|_| throw(ForgeError::TooLarge { bytes: pixels * 4 }.code()))?;
        dst.resize(bytes, 0);
        Ok(Stitcher {
            dst,
            width,
            height,
            src_scale,
            dst_scale,
        })
    }

    /// Writes one tile. `tileRgba` is straight RGBA8 of `(padL + w + padR) * srcScale` by `(padT + h + padB) * srcScale`.
    pub fn add(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "Uint8Array")] tile_rgba: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "TileSpec")] tile: &JsValue,
    ) -> Result<(), JsError> {
        let spec = tile_spec(tile).map_err(throw)?;
        let src = byte_array(tile_rgba).map_err(throw)?;
        let len = src.length();
        // the expected size is computed from the tile before the copy; a wrong length never reaches wasm memory
        let s = u64::from(self.src_scale);
        let expect = (u64::from(spec.pad_l) + u64::from(spec.w) + u64::from(spec.pad_r))
            .checked_mul(s)
            .and_then(|a| {
                (u64::from(spec.pad_t) + u64::from(spec.h) + u64::from(spec.pad_b))
                    .checked_mul(s)
                    .and_then(|b| a.checked_mul(b))
            })
            .and_then(|n| n.checked_mul(4));
        if expect != Some(u64::from(len)) {
            return Err(throw(corrupt("tile length mismatch")));
        }
        let pixels = copy_in(&src, len).map_err(throw)?;
        image_forge_core::stitch_tile(
            &mut self.dst,
            self.width,
            self.height,
            &pixels,
            &spec,
            self.src_scale,
            self.dst_scale,
        )
        .map_err(|e| throw(e.code()))
    }

    /// The finished straight RGBA8 image; the stitcher is consumed.
    pub fn finish(self) -> Vec<u8> {
        self.dst
    }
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
    fn dimensions_must_be_u32_integers() {
        assert_eq!(dimension_from(Some(0.0)), Ok(0));
        assert_eq!(dimension_from(Some(7071.0)), Ok(7071));
        assert_eq!(dimension_from(Some(4_294_967_295.0)), Ok(u32::MAX));
        for bad in [
            None,
            Some(f64::NAN),
            Some(f64::INFINITY),
            Some(-1.0),
            Some(-0.5),
            Some(1.5),
            Some(4_294_967_296.0),
        ] {
            assert_eq!(dimension_from(bad), Err("corrupt"), "{bad:?}");
        }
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
