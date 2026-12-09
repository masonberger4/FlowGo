//! Error and warning types.

use std::fmt;
use std::io;

/// Why an FCS file could not be read.
///
/// Every failure is reported through this type. The reader never panics on
/// malformed input.
#[derive(Debug)]
#[non_exhaustive]
pub enum FcsError {
    /// The underlying file could not be read.
    Io(io::Error),
    /// The file does not start with an `FCS` signature.
    NotFcs,
    /// The file declares an FCS version this reader does not know.
    UnsupportedVersion(String),
    /// The fixed-size HEADER segment is malformed.
    BadHeader(String),
    /// The TEXT segment is malformed.
    BadText(String),
    /// A keyword the reader cannot work without is absent.
    MissingKeyword(String),
    /// A keyword holds a value the reader cannot interpret.
    BadKeyword {
        /// Keyword name.
        key: String,
        /// The value as found, shortened if long.
        value: String,
    },
    /// The file is valid FCS but uses a feature this reader does not support.
    Unsupported(String),
    /// The DATA segment does not match what the TEXT segment declares.
    BadData(String),
    /// A safety limit from [`crate::ReadOptions`] was exceeded.
    LimitExceeded(String),
    /// A parameter or event index is out of range.
    OutOfRange(String),
}

impl fmt::Display for FcsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FcsError::Io(e) => write!(f, "I/O error: {e}"),
            FcsError::NotFcs => write!(f, "not an FCS file"),
            FcsError::UnsupportedVersion(v) => write!(f, "unsupported FCS version {v:?}"),
            FcsError::BadHeader(m) => write!(f, "malformed FCS header: {m}"),
            FcsError::BadText(m) => write!(f, "malformed TEXT segment: {m}"),
            FcsError::MissingKeyword(k) => write!(f, "required keyword {k} is missing"),
            FcsError::BadKeyword { key, value } => {
                write!(f, "keyword {key} has an unusable value {value:?}")
            }
            FcsError::Unsupported(m) => write!(f, "unsupported: {m}"),
            FcsError::BadData(m) => write!(f, "malformed DATA segment: {m}"),
            FcsError::LimitExceeded(m) => write!(f, "limit exceeded: {m}"),
            FcsError::OutOfRange(m) => write!(f, "out of range: {m}"),
        }
    }
}

impl std::error::Error for FcsError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            FcsError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for FcsError {
    fn from(e: io::Error) -> Self {
        FcsError::Io(e)
    }
}

/// Shortens a keyword value for use in an error message.
pub(crate) fn clip(value: &str) -> String {
    const MAX: usize = 60;
    if value.len() <= MAX {
        return value.to_owned();
    }
    let mut end = MAX;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &value[..end])
}

/// What kind of deviation a [`Warning`] reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum WarningKind {
    /// A segment runs past the end of the file and was cut short.
    SegmentPastEnd,
    /// TEXT could only be parsed by treating doubled delimiters as empty values.
    EmptyValueDelimiters,
    /// TEXT ends with a keyword that has no value.
    DanglingKeyword,
    /// HEADER and TEXT disagree on where the DATA segment is.
    DataOffsetMismatch,
    /// The DATA segment holds a different number of events than `$TOT`.
    EventCountMismatch,
    /// A keyword the standard requires is absent and a default was used.
    DefaultedKeyword,
    /// A keyword value was not understood and a default was used.
    IgnoredKeyword,
}

/// A deviation from the standard that the reader worked around.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Warning {
    /// The category, for programmatic handling.
    pub kind: WarningKind,
    /// A human-readable explanation.
    pub detail: String,
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.detail)
    }
}

pub(crate) fn warn(list: &mut Vec<Warning>, kind: WarningKind, detail: impl Into<String>) {
    // A hostile file must not be able to grow this list without bound.
    const MAX_WARNINGS: usize = 64;
    if list.len() < MAX_WARNINGS {
        list.push(Warning {
            kind,
            detail: detail.into(),
        });
    }
}
