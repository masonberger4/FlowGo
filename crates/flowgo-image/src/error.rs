//! The error type.

use std::fmt;
use std::io;

/// Why a cell image file could not be read.
///
/// Every failure is reported through this type. The reader never panics on
/// malformed input.
#[derive(Debug)]
#[non_exhaustive]
pub enum ImageError {
    /// The underlying file could not be read.
    Io(io::Error),
    /// The file does not start with a TIFF signature.
    NotTiff,
    /// The file is a valid TIFF but uses a feature this reader does not
    /// support, such as compression, tiles or color pages.
    Unsupported(String),
    /// The file's structure is malformed or points outside the file.
    BadFile(String),
    /// The file is not a zip archive, or its end is missing.
    NotZip,
    /// The zip archive is damaged, or the image inside it is.
    BadZip(String),
    /// A safety limit ([`crate::MAX_CHANNELS`], [`crate::MAX_PIXELS`]) was
    /// exceeded.
    LimitExceeded(String),
    /// A channel index is out of range.
    OutOfRange(String),
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImageError::Io(e) => write!(f, "I/O error: {e}"),
            ImageError::NotTiff => write!(f, "not a TIFF file"),
            ImageError::Unsupported(m) => write!(f, "unsupported: {m}"),
            ImageError::BadFile(m) => write!(f, "malformed TIFF: {m}"),
            ImageError::NotZip => write!(f, "not a zip file, or an incomplete one"),
            ImageError::BadZip(m) => write!(f, "damaged zip file: {m}"),
            ImageError::LimitExceeded(m) => write!(f, "limit exceeded: {m}"),
            ImageError::OutOfRange(m) => write!(f, "out of range: {m}"),
        }
    }
}

impl std::error::Error for ImageError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ImageError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for ImageError {
    fn from(e: io::Error) -> Self {
        ImageError::Io(e)
    }
}
