/// Image formats known to the converter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    Jpeg,
    Png,
    WebP,
    Avif,
    Gif,
    Bmp,
    Ico,
    Tiff,
    Tga,
    Qoi,
    Pnm,
    Svg,
}

impl Format {
    pub const ALL: [Format; 12] = [
        Format::Jpeg,
        Format::Png,
        Format::WebP,
        Format::Avif,
        Format::Gif,
        Format::Bmp,
        Format::Ico,
        Format::Tiff,
        Format::Tga,
        Format::Qoi,
        Format::Pnm,
        Format::Svg,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Jpeg => "jpeg",
            Self::Png => "png",
            Self::WebP => "webp",
            Self::Avif => "avif",
            Self::Gif => "gif",
            Self::Bmp => "bmp",
            Self::Ico => "ico",
            Self::Tiff => "tiff",
            Self::Tga => "tga",
            Self::Qoi => "qoi",
            Self::Pnm => "pnm",
            Self::Svg => "svg",
        }
    }

    /// Case-insensitive; also accepts the aliases `jpg` and `tif`.
    pub fn from_name(s: &str) -> Option<Format> {
        if s.eq_ignore_ascii_case("jpg") {
            Some(Self::Jpeg)
        } else if s.eq_ignore_ascii_case("tif") {
            Some(Self::Tiff)
        } else {
            Self::ALL
                .into_iter()
                .find(|f| f.name().eq_ignore_ascii_case(s))
        }
    }

    pub fn mime(self) -> &'static str {
        match self {
            Self::Jpeg => "image/jpeg",
            Self::Png => "image/png",
            Self::WebP => "image/webp",
            Self::Avif => "image/avif",
            Self::Gif => "image/gif",
            Self::Bmp => "image/bmp",
            Self::Ico => "image/x-icon",
            Self::Tiff => "image/tiff",
            Self::Tga => "image/x-tga",
            Self::Qoi => "image/qoi",
            Self::Pnm => "image/x-portable-anymap",
            Self::Svg => "image/svg+xml",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            other => other.name(),
        }
    }

    /// Whether core can decode it. AVIF is decoded by the browser instead.
    pub fn core_reads(self) -> bool {
        !matches!(self, Self::Avif)
    }

    /// Whether this build of core can encode it. SVG is input-only; AVIF needs the `avif-encode` feature (the
    /// browser's main package is built without it and the AVIF package encodes instead).
    pub fn core_writes(self) -> bool {
        match self {
            Self::Svg => false,
            Self::Avif => cfg!(feature = "avif-encode"),
            _ => true,
        }
    }
}
