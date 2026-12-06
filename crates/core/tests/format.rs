#![allow(clippy::unwrap_used, clippy::expect_used)]

use image_forge_core::{ForgeError, Format};

#[test]
fn from_name_is_case_insensitive_and_accepts_aliases() {
    assert_eq!(Format::from_name("JPG"), Some(Format::Jpeg));
    assert_eq!(Format::from_name("tif"), Some(Format::Tiff));
    assert_eq!(Format::from_name("exe"), None);
}

#[test]
fn all_formats_round_trip_by_name() {
    assert_eq!(Format::ALL.len(), 12);
    for f in Format::ALL {
        assert_eq!(Format::from_name(f.name()), Some(f));
    }
}

#[test]
fn extension_and_mime() {
    assert_eq!(Format::Jpeg.extension(), "jpg");
    assert_eq!(Format::Jpeg.mime(), "image/jpeg");
    assert_eq!(Format::Svg.mime(), "image/svg+xml");
}

#[test]
fn capabilities() {
    assert!(!Format::Avif.core_reads());
    assert!(!Format::Svg.core_writes());
    assert!(Format::Png.core_reads() && Format::Png.core_writes());
}

#[test]
fn error_codes_are_stable() {
    assert_eq!(
        ForgeError::TooManyPixels { pixels: 1 }.code(),
        "too_many_pixels"
    );
    assert_eq!(ForgeError::TooLarge { bytes: 1 }.code(), "too_large");
    assert_eq!(ForgeError::UnknownFormat.code(), "unknown_format");
    assert_eq!(
        ForgeError::Unsupported {
            format: Format::Svg,
            write: true
        }
        .code(),
        "unsupported"
    );
    assert_eq!(ForgeError::Corrupt("x".into()).code(), "corrupt");
    assert_eq!(ForgeError::Encode("x".into()).code(), "encode_failed");
}

#[test]
fn from_name_edge_inputs() {
    assert_eq!(Format::from_name(""), None);
    assert_eq!(Format::from_name("JPEG"), Some(Format::Jpeg));
    assert_eq!(Format::from_name("jPg"), Some(Format::Jpeg));
    assert_eq!(Format::from_name("TIF"), Some(Format::Tiff));
    assert_eq!(Format::from_name(".png"), None);
    assert_eq!(Format::from_name("pnġ"), None);
}
