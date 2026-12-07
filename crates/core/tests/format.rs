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
fn all_entries_are_distinct() {
    for (i, a) in Format::ALL.iter().enumerate() {
        for b in &Format::ALL[i + 1..] {
            assert_ne!(a, b);
            assert_ne!(a.name(), b.name());
            assert_ne!(a.mime(), b.mime());
            assert_ne!(a.extension(), b.extension());
        }
    }
}

#[test]
fn exact_table_for_every_format() {
    // (format, name, extension, mime, core_reads, core_writes)
    let table = [
        (Format::Jpeg, "jpeg", "jpg", "image/jpeg", true, true),
        (Format::Png, "png", "png", "image/png", true, true),
        (Format::WebP, "webp", "webp", "image/webp", true, true),
        (Format::Avif, "avif", "avif", "image/avif", false, true),
        (Format::Gif, "gif", "gif", "image/gif", true, true),
        (Format::Bmp, "bmp", "bmp", "image/bmp", true, true),
        (Format::Ico, "ico", "ico", "image/x-icon", true, true),
        (Format::Tiff, "tiff", "tiff", "image/tiff", true, true),
        (Format::Tga, "tga", "tga", "image/x-tga", true, true),
        (Format::Qoi, "qoi", "qoi", "image/qoi", true, true),
        (
            Format::Pnm,
            "pnm",
            "pnm",
            "image/x-portable-anymap",
            true,
            true,
        ),
        (Format::Svg, "svg", "svg", "image/svg+xml", true, false),
    ];
    assert_eq!(table.len(), Format::ALL.len());
    for (i, (f, name, ext, mime, reads, writes)) in table.into_iter().enumerate() {
        assert_eq!(Format::ALL[i], f, "ALL order");
        assert_eq!(f.name(), name);
        assert_eq!(f.extension(), ext);
        assert_eq!(f.mime(), mime);
        assert_eq!(f.core_reads(), reads, "{name} core_reads");
        assert_eq!(f.core_writes(), writes, "{name} core_writes");
        if f != Format::Jpeg {
            assert_eq!(f.extension(), f.name());
        }
    }
}

#[test]
fn error_display_is_fixed_text() {
    assert_eq!(
        ForgeError::TooLarge { bytes: 5 }.to_string(),
        "file is too large (5 bytes)"
    );
    assert_eq!(
        ForgeError::TooManyPixels { pixels: 7 }.to_string(),
        "image has too many pixels (7)"
    );
    assert_eq!(
        ForgeError::UnknownFormat.to_string(),
        "unknown image format"
    );
    assert_eq!(
        ForgeError::Unsupported {
            format: Format::Svg,
            write: true
        }
        .to_string(),
        "svg is not supported for writing"
    );
    assert_eq!(
        ForgeError::Unsupported {
            format: Format::Avif,
            write: false
        }
        .to_string(),
        "avif is not supported for reading"
    );
    assert_eq!(ForgeError::Corrupt("x").to_string(), "corrupt image: x");
    assert_eq!(ForgeError::Encode("y").to_string(), "encoding failed: y");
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
    assert_eq!(ForgeError::Corrupt("x").code(), "corrupt");
    assert_eq!(ForgeError::Encode("x").code(), "encode_failed");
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
