//! JS boundary: one function, fixed error codes like the main package.

use js_sys::{ArrayBuffer, Uint8Array, Uint8ClampedArray};
use wasm_bindgen::prelude::*;

#[cfg(feature = "threads")]
#[allow(unused_imports)] // re-exported for the generated glue (`initThreadPool`)
pub use wasm_bindgen_rayon::init_thread_pool;

use crate::{Code, check_len, encode_avif as encode};

#[wasm_bindgen(typescript_custom_section)]
const TS_TYPES: &str = r#"
/** Encodes straight-alpha RGBA8 pixels (`width * height * 4` bytes, `ImageData.data` works too) as AVIF. `quality` 1..=100. Throws an `Error` whose message is a fixed code. */
export function encodeAvif(rgba: Uint8Array | Uint8ClampedArray, width: number, height: number, quality: number): Uint8Array;
"#;

fn throw(code: Code) -> JsError {
    JsError::new(code)
}

/// A JS number that is an integer in `0..=max`; everything else (NaN, fractions, strings, BigInt) is `corrupt`.
fn integer(value: &JsValue, max: u32) -> Result<u32, Code> {
    match value.as_f64() {
        Some(f) if f.fract() == 0.0 && (0.0..=f64::from(max)).contains(&f) => Ok(f as u32),
        _ => Err("corrupt"),
    }
}

/// A real `Uint8Array` or `Uint8ClampedArray`; anything else, including look-alikes, is `corrupt`.
fn byte_array(value: &JsValue) -> Result<Uint8Array, Code> {
    let ok = ArrayBuffer::is_view(value)
        && (value.is_instance_of::<Uint8Array>() || value.is_instance_of::<Uint8ClampedArray>());
    if !ok {
        return Err("corrupt");
    }
    Ok(value.clone().unchecked_into())
}

#[wasm_bindgen(js_name = encodeAvif, skip_typescript)]
pub fn encode_avif(
    rgba: &JsValue,
    width: &JsValue,
    height: &JsValue,
    quality: &JsValue,
) -> Result<Vec<u8>, JsError> {
    let (w, h) = (
        integer(width, u32::MAX).map_err(throw)?,
        integer(height, u32::MAX).map_err(throw)?,
    );
    let q = integer(quality, 255).map_err(throw)? as u8;
    let src = byte_array(rgba).map_err(throw)?;
    let len = src.length(); // read once
    check_len(u64::from(len), w, h).map_err(throw)?;
    let view = src.subarray(0, len);
    if view.length() != len {
        return Err(throw("corrupt"));
    }
    let n = usize::try_from(len).map_err(|_| throw("too_large"))?;
    let mut buf = Vec::new();
    buf.try_reserve_exact(n).map_err(|_| throw("too_large"))?;
    buf.resize(n, 0);
    view.copy_to(&mut buf);
    encode(buf, w, h, q).map_err(throw)
}
