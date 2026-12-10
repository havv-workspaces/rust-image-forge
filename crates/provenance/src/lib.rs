//! Content Credentials (C2PA): is there a manifest, do its signature and hashes verify, who signed it, what was done.
//!
//! Verification is offline and uses no trust list: [`State::Valid`] means the signature and every hash check out,
//! NOT that the signer is trustworthy (that would be [`State::Trusted`], which needs a configured trust anchor and
//! never occurs here). Output text comes from the file and is cut to a short, control-free string.
#![forbid(unsafe_code)]

use std::io::Cursor;

use c2pa::Reader;
use shared_img_meta::{Format, detect};

#[cfg(target_arch = "wasm32")]
mod wasm;

/// Largest accepted input, same as the converter's.
pub const MAX_BYTES: usize = 52_428_800;

/// Longest text taken from a manifest.
const MAX_TEXT: usize = 128;
/// Most action names listed.
const MAX_ACTIONS: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// No Content Credentials in the file.
    None,
    /// A manifest is present but fails its checks (or was altered after signing).
    Invalid,
    /// Credentials are present but could not be read or checked here (for example a remote manifest that
    /// would have to be fetched): says nothing about tampering.
    Unreadable,
    /// Signature and hashes verify; the signer is not checked against a trust list.
    Valid,
    /// Valid and signed by a trusted root (not produced without a trust list).
    Trusted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub state: State,
    pub claim_generator: Option<String>,
    pub signer: Option<String>,
    pub signed_at: Option<String>,
    /// Action names such as `c2pa.created`, `c2pa.edited`.
    pub actions: Vec<String>,
    /// An action declares generative-AI output (`trainedAlgorithmicMedia` and its composites).
    pub ai_generated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    TooLarge,
    /// Not a JPEG, PNG or WebP.
    Unsupported,
}

fn clean(s: &str) -> Option<String> {
    let t: String = s
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_TEXT)
        .collect();
    let t = t.trim().to_owned();
    (!t.is_empty()).then_some(t)
}

fn none() -> Summary {
    Summary {
        state: State::None,
        claim_generator: None,
        signer: None,
        signed_at: None,
        actions: Vec::new(),
        ai_generated: false,
    }
}

const ACTIONS_LABEL: &str = "c2pa.actions";

/// Action names and the AI flag of one actions assertion. A declared source type `trainedAlgorithmicMedia` (or a
/// composite with it) anywhere in the assertion, including v2 templates, marks the image as AI generated; plain
/// `algorithmicMedia` and camera captures do not.
fn actions_from_json(v: &serde_json::Value) -> (Vec<String>, bool) {
    fn ai_source(v: &serde_json::Value, depth: u32) -> bool {
        if depth > 8 {
            return false;
        }
        match v {
            serde_json::Value::Object(m) => m.iter().any(|(k, x)| {
                (k == "digitalSourceType"
                    && x.as_str()
                        .is_some_and(|s| s.to_ascii_lowercase().contains("trainedalgorithmic")))
                    || ai_source(x, depth + 1)
            }),
            serde_json::Value::Array(a) => a.iter().any(|x| ai_source(x, depth + 1)),
            _ => false,
        }
    }
    let names = v
        .get("actions")
        .and_then(serde_json::Value::as_array)
        .map(|list| {
            let mut out: Vec<String> = Vec::new();
            for name in list
                .iter()
                .filter_map(|a| a.get("action")?.as_str())
                .filter_map(clean)
            {
                if out.len() < MAX_ACTIONS && !out.contains(&name) {
                    out.push(name);
                }
            }
            out
        })
        .unwrap_or_default();
    (names, ai_source(v, 0))
}

/// Reads and verifies the Content Credentials of a JPEG, PNG or WebP.
pub fn summarize(bytes: &[u8]) -> Result<Summary, Error> {
    if bytes.len() > MAX_BYTES {
        return Err(Error::TooLarge);
    }
    let mime = match detect(bytes) {
        Some(Format::Jpeg) => "image/jpeg",
        Some(Format::Png) => "image/png",
        Some(Format::WebP) => "image/webp",
        None => return Err(Error::Unsupported),
    };
    let reader = match Reader::default().with_stream(mime, Cursor::new(bytes)) {
        Ok(r) => r,
        // no manifest store in the file
        Err(
            c2pa::Error::JumbfNotFound
            | c2pa::Error::JumbfBoxNotFound
            | c2pa::Error::UnsupportedType,
        ) => return Ok(none()),
        // something is there but cannot be read: not the same as altered
        Err(_) => {
            return Ok(Summary {
                state: State::Unreadable,
                ..none()
            });
        }
    };
    let state = match reader.validation_state() {
        c2pa::ValidationState::Invalid => State::Invalid,
        c2pa::ValidationState::Valid => State::Valid,
        c2pa::ValidationState::Trusted => State::Trusted,
    };
    let mut out = Summary { state, ..none() };
    if let Some(m) = reader.active_manifest() {
        out.claim_generator = m.claim_generator().and_then(clean);
        if let Some(sig) = m.signature_info() {
            out.signer = sig
                .common_name
                .as_deref()
                .or(sig.issuer.as_deref())
                .and_then(clean);
            out.signed_at = sig.time.as_deref().and_then(clean);
        }
        // every actions assertion (v1, v2, several instances), read as JSON so no schema version is missed
        for assertion in m
            .assertions()
            .iter()
            .filter(|a| a.label().starts_with(ACTIONS_LABEL))
        {
            if let Ok(value) = assertion.value() {
                let (names, ai) = actions_from_json(value);
                for name in names {
                    if out.actions.len() < MAX_ACTIONS && !out.actions.contains(&name) {
                        out.actions.push(name);
                    }
                }
                out.ai_generated |= ai;
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const AI: &str = "http://cv.iptc.org/newscodes/digitalsourcetype/trainedAlgorithmicMedia";

    #[test]
    fn actions_and_the_ai_flag_come_from_the_assertion_json() {
        let v = json!({"actions": [{"action": "c2pa.created", "digitalSourceType": AI}, {"action": "c2pa.edited"}, {"action": "c2pa.edited"}]});
        assert_eq!(
            actions_from_json(&v),
            (
                vec!["c2pa.created".to_owned(), "c2pa.edited".to_owned()],
                true
            )
        );
    }

    #[test]
    fn the_v2_template_source_type_counts_too() {
        let v = json!({"actions": [{"action": "c2pa.created"}], "templates": [{"action": "c2pa.created", "digitalSourceType": "http://cv.iptc.org/newscodes/digitalsourcetype/compositeWithTrainedAlgorithmicMedia"}]});
        assert!(actions_from_json(&v).1);
    }

    #[test]
    fn camera_and_plain_algorithmic_sources_are_not_ai() {
        for src in [
            "http://cv.iptc.org/newscodes/digitalsourcetype/digitalCapture",
            "http://cv.iptc.org/newscodes/digitalsourcetype/algorithmicMedia",
            "digitalCapture",
        ] {
            let v = json!({"actions": [{"action": "c2pa.created", "digitalSourceType": src}]});
            assert!(!actions_from_json(&v).1, "{src}");
        }
    }

    #[test]
    fn odd_shapes_neither_panic_nor_invent_anything() {
        for v in [
            json!(null),
            json!("x"),
            json!({"actions": "no"}),
            json!({"actions": [1, null, {"action": 5}, {"digitalSourceType": 7}]}),
            json!([[[[]]]]),
        ] {
            assert_eq!(actions_from_json(&v), (Vec::new(), false));
        }
        let many: Vec<_> = (0..100)
            .map(|i| json!({"action": format!("a{i}")}))
            .collect();
        assert_eq!(
            actions_from_json(&json!({"actions": many})).0.len(),
            MAX_ACTIONS
        );
    }

    #[test]
    fn a_plain_image_has_no_credentials() {
        let jpeg = [0xff, 0xd8, 0xff, 0xda, 0, 2, 0x12, 0x34, 0xff, 0xd9];
        assert_eq!(summarize(&jpeg).unwrap().state, State::None);
    }

    #[test]
    fn unknown_formats_and_oversized_input_are_errors() {
        assert_eq!(summarize(b"GIF89a....").err(), Some(Error::Unsupported));
        assert_eq!(summarize(b"").err(), Some(Error::Unsupported));
        let big = vec![0u8; MAX_BYTES + 1];
        assert_eq!(summarize(&big).err(), Some(Error::TooLarge));
    }

    #[test]
    fn damaged_files_never_panic() {
        let base: Vec<u8> = [
            &[0xff, 0xd8][..],
            &[0xff, 0xeb, 0, 20],
            b"JP\0\0\0\0\0\0jumb c2pa dat",
            &[0xff, 0xda, 0, 2, 1, 2, 0xff, 0xd9],
        ]
        .concat();
        for len in 0..=base.len() {
            let _ = summarize(&base[..len]);
        }
        for at in 0..base.len() {
            let mut m = base.clone();
            m[at] ^= 0xff;
            let _ = summarize(&m);
        }
    }
}
