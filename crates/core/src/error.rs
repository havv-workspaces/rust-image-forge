use crate::Format;

/// Conversion failure. `code()` values are a stable contract with the UI.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ForgeError {
    #[error("file is too large ({bytes} bytes)")]
    TooLarge { bytes: u64 },
    #[error("image has too many pixels ({pixels})")]
    TooManyPixels { pixels: u64 },
    #[error("unknown image format")]
    UnknownFormat,
    #[error("{} is not supported for {}", .format.name(), if *.write { "writing" } else { "reading" })]
    Unsupported { format: Format, write: bool },
    #[error("corrupt image: {0}")]
    Corrupt(String),
    #[error("encoding failed: {0}")]
    Encode(String),
}

impl ForgeError {
    /// Stable machine-readable code the UI maps to a message.
    pub fn code(&self) -> &'static str {
        match self {
            Self::TooLarge { .. } => "too_large",
            Self::TooManyPixels { .. } => "too_many_pixels",
            Self::UnknownFormat => "unknown_format",
            Self::Unsupported { .. } => "unsupported",
            Self::Corrupt(_) => "corrupt",
            Self::Encode(_) => "encode_failed",
        }
    }
}
