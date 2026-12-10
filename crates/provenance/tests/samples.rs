//! Real signed files: the sample images shipped inside the `c2pa` crate itself (found in the Cargo registry,
//! nothing is copied into this repository). The tests skip, loudly, when the crate sources are not unpacked.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use image_forge_provenance::{State, summarize};

fn sample(name: &str) -> Option<Vec<u8>> {
    let home = std::env::var_os("CARGO_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .or_else(|| std::env::var_os("HOME"))
                .map(|h| std::path::PathBuf::from(h).join(".cargo"))
        })?;
    for registry in std::fs::read_dir(home.join("registry").join("src"))
        .ok()?
        .flatten()
    {
        for krate in std::fs::read_dir(registry.path()).ok()?.flatten() {
            if !krate
                .file_name()
                .to_string_lossy()
                .starts_with("c2pa-0.92.5")
            {
                continue;
            }
            let dir = krate
                .path()
                .join("src/identity/tests/fixtures/claim_aggregation/ica_validation");
            if let Ok(bytes) = std::fs::read(dir.join(name)) {
                return Some(bytes);
            }
        }
    }
    // On a developer machine a missing sample is a skip; in CI it would silently disable the real-file tests.
    assert!(
        std::env::var_os("CI").is_none(),
        "c2pa sample {name} not found in the cargo registry"
    );
    eprintln!("SKIPPED: c2pa sample {name} not found in the cargo registry");
    None
}

#[test]
fn a_signed_image_verifies_and_reports_its_claims() {
    let Some(bytes) = sample("success.jpg") else {
        return;
    };
    let s = summarize(&bytes).unwrap();
    assert_eq!(s.state, State::Valid);
    assert!(s.claim_generator.is_some() || s.signer.is_some());
}

#[test]
fn a_changed_pixel_makes_it_invalid() {
    let Some(mut bytes) = sample("success.jpg") else {
        return;
    };
    let at = bytes.len() * 9 / 10;
    bytes[at] ^= 0xff;
    assert_eq!(summarize(&bytes).unwrap().state, State::Invalid);
}

#[test]
fn a_manifest_that_fails_its_checks_is_invalid() {
    let Some(bytes) = sample("invalid_cose_sign1.jpg") else {
        return;
    };
    assert_eq!(summarize(&bytes).unwrap().state, State::Invalid);
}
