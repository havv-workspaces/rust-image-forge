#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "fixtures.rs"]
mod fixtures;

use std::time::{Duration, Instant};

use image_forge_core::{ForgeError, Limits, probe};

fn lim() -> Limits {
    Limits::default()
}

#[test]
fn svg_entity_bomb_is_rejected_fast() {
    // `<svg` hidden in a comment bypasses the sniff window rule; entities multiply 10_000 x.
    let mut s = String::from("<?xml version=\"1.0\"?><!--<svg--><!DOCTYPE svg [<!ENTITY big \"");
    s.push_str(&"A".repeat(10_000));
    s.push_str("\"><!ENTITY a \"");
    s.push_str(&"&big;".repeat(250));
    s.push_str("\">]><svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1\" height=\"1\"><desc>");
    s.push_str(&"&a;".repeat(40));
    s.push_str("</desc></svg>");
    let start = Instant::now();
    let r = probe(s.as_bytes(), &lim());
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "{:?}",
        start.elapsed()
    );
    assert!(matches!(r, Err(ForgeError::Corrupt(_))), "{r:?}");
}

#[test]
fn svg_deep_nesting_is_corrupt_not_stack_overflow() {
    let mut s =
        String::from("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\">");
    s.push_str(&"<g>".repeat(1000));
    s.push_str(&"</g>".repeat(1000));
    s.push_str("</svg>");
    let r = std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(move || probe(s.as_bytes(), &Limits::default()))
        .unwrap()
        .join()
        .unwrap();
    assert!(matches!(r, Err(ForgeError::Corrupt(_))), "{r:?}");
}

#[test]
fn moderately_nested_svg_still_probes() {
    let mut s =
        String::from("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\">");
    s.push_str(&"<g>".repeat(50));
    s.push_str(&"</g>".repeat(50));
    s.push_str("</svg>");
    assert!(probe(s.as_bytes(), &lim()).is_ok());
}

#[test]
fn corrupt_messages_never_echo_input() {
    let markers = ["MySecretProjectName", "secretprefix", "confidential"];
    let inputs: Vec<Vec<u8>> = vec![
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1\" height=\"1\">&MySecretProjectName;</svg>".to_vec(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1\" height=\"1\"><secretprefix:g/></svg>".to_vec(),
        b"P7\nconfidential 1\nENDHDR\n".to_vec(),
        b"P7\nWIDTH confidential\nENDHDR\n".to_vec(),
    ];
    for input in inputs {
        let e = probe(&input, &lim()).unwrap_err();
        let text = format!("{e} {e:?}");
        for m in markers {
            assert!(!text.contains(m), "{m} leaked in {text}");
        }
        assert!(matches!(e, ForgeError::Corrupt(_)), "{e:?}");
    }
}
