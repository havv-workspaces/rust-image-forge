#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "fixtures.rs"]
mod fixtures;

use image_forge_core::{ForgeError, Limits, probe};

fn lim() -> Limits {
    Limits::default()
}

#[test]
fn corrupt_messages_never_echo_input() {
    let markers = ["MySecretProjectName", "secretprefix", "confidential"];
    let inputs: Vec<Vec<u8>> = vec![
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"&MySecretProjectName;\" height=\"1\"/>".to_vec(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1\" height=\"1\" secretprefix:x=\"1\"/>".to_vec(),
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
