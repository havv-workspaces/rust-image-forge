//! JS boundary: one function, fixed error codes like the main package.

use js_sys::{ArrayBuffer, Uint8Array, Uint8ClampedArray};
use serde::Serialize;
use wasm_bindgen::prelude::*;

use crate::{Error, MAX_BYTES, State, summarize};

#[wasm_bindgen(typescript_custom_section)]
const TS_TYPES: &str = r#"
export interface Provenance {
  /** `none`: no Content Credentials; `invalid`: present but failing its checks or altered; `unreadable`: present but could not be read or checked here (not a sign of tampering); `valid`: signature and hashes verify (signer NOT checked against a trust list); `trusted`: valid and signed by a trusted root. */
  state: "none" | "invalid" | "unreadable" | "valid" | "trusted";
  claimGenerator?: string;
  signer?: string;
  signedAt?: string;
  actions: string[];
  aiGenerated: boolean;
}
"#;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Out {
    state: &'static str,
    claim_generator: Option<String>,
    signer: Option<String>,
    signed_at: Option<String>,
    actions: Vec<String>,
    ai_generated: bool,
}

/// Reads and verifies the Content Credentials of a JPEG, PNG or WebP (offline, no trust list).
#[wasm_bindgen(js_name = verifyProvenance, unchecked_return_type = "Provenance")]
pub fn verify_provenance(
    #[wasm_bindgen(unchecked_param_type = "Uint8Array")] bytes: &JsValue,
) -> Result<JsValue, JsError> {
    let is_bytes = ArrayBuffer::is_view(bytes)
        && (bytes.is_instance_of::<Uint8Array>() || bytes.is_instance_of::<Uint8ClampedArray>());
    if !is_bytes {
        return Err(JsError::new("corrupt"));
    }
    let src: Uint8Array = bytes.clone().unchecked_into();
    let len = src.length() as usize;
    if len > MAX_BYTES {
        return Err(JsError::new("too_large"));
    }
    let mut buf = vec![0u8; len];
    src.copy_to(&mut buf);
    let s = summarize(&buf).map_err(|e| {
        JsError::new(match e {
            Error::TooLarge => "too_large",
            Error::Unsupported => "unknown_format",
        })
    })?;
    let out = Out {
        state: match s.state {
            State::None => "none",
            State::Invalid => "invalid",
            State::Unreadable => "unreadable",
            State::Valid => "valid",
            State::Trusted => "trusted",
        },
        claim_generator: s.claim_generator,
        signer: s.signer,
        signed_at: s.signed_at,
        actions: s.actions,
        ai_generated: s.ai_generated,
    };
    serde::Serialize::serialize(&out, &serde_wasm_bindgen::Serializer::new())
        .map_err(|_| JsError::new("encode_failed"))
}
