//! The AVIF encoder is a cargo feature (`avif-encode`, on by default). Without it, AVIF output is refused as
//! `unsupported` before any decoding; with it, it works. Run the "off" half with
//! `cargo test -p image-forge-core --no-default-features --test avif_feature`.
#[cfg(not(feature = "avif-encode"))]
use image_forge_core::ForgeError;
use image_forge_core::{Format, Limits, Options, convert, encode, prepare_rgba};

fn png() -> Vec<u8> {
    let opts = Options::default();
    let img = prepare_rgba(vec![200; 8 * 8 * 4], 8, 8, &opts, &Limits::default()).expect("prepare");
    encode(&img, &opts).expect("png")
}

fn avif_opts() -> Options {
    Options {
        target: Format::Avif,
        ..Options::default()
    }
}

#[cfg(not(feature = "avif-encode"))]
#[test]
fn without_the_feature_avif_output_is_unsupported_before_decoding() {
    let err = convert(&png(), &avif_opts(), &Limits::default()).unwrap_err();
    assert!(matches!(
        err,
        ForgeError::Unsupported {
            format: Format::Avif,
            write: true
        }
    ));
    // garbage input must not be probed first: the answer is the same
    let err = convert(b"not an image", &avif_opts(), &Limits::default()).unwrap_err();
    assert_eq!(err.code(), "unsupported");
}

#[cfg(not(feature = "avif-encode"))]
#[test]
fn without_the_feature_other_targets_still_work() {
    let jpeg = Options {
        target: Format::Jpeg,
        ..Options::default()
    };
    assert!(convert(&png(), &jpeg, &Limits::default()).is_ok());
}

#[cfg(feature = "avif-encode")]
#[test]
fn with_the_feature_avif_output_works() {
    let out = convert(&png(), &avif_opts(), &Limits::default()).expect("avif");
    assert_eq!(&out[4..8], b"ftyp");
}

/// `formats()` in the browser is built from this flag: it must not offer an encoder the build does not have.
#[test]
fn core_writes_reflects_the_feature() {
    assert_eq!(Format::Avif.core_writes(), cfg!(feature = "avif-encode"));
    assert!(Format::Jpeg.core_writes());
    assert!(!Format::Svg.core_writes());
}
