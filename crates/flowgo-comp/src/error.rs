//! The error type of compensation and unmixing.

use std::fmt;

use flowgo_cache::CacheError;
use flowgo_fcs::FcsError;

/// Anything that can go wrong while reading, building or applying a matrix.
#[derive(Debug)]
#[non_exhaustive]
pub enum CompError {
    /// The matrix, or a request made of it, does not hold together: a wrong
    /// number of values, a name used twice, a value that is not a number.
    Invalid(String),
    /// The matrix cannot be solved, because two of its rows describe the same
    /// signal or one of them is empty.
    Singular(String),
    /// Text that should hold a matrix could not be read as one.
    Parse(String),
    /// The matrix does not fit the file: detectors it needs are not among
    /// the file's parameters.
    Mismatch(String),
    /// The FCS file could not be read.
    Fcs(FcsError),
    /// The event cache refused something.
    Cache(CacheError),
}

impl fmt::Display for CompError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CompError::Invalid(what) => write!(f, "invalid matrix: {what}"),
            CompError::Singular(what) => write!(f, "the matrix cannot be solved: {what}"),
            CompError::Parse(what) => write!(f, "cannot read the matrix: {what}"),
            CompError::Mismatch(what) => write!(f, "the matrix does not fit the file: {what}"),
            CompError::Fcs(e) => write!(f, "{e}"),
            CompError::Cache(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for CompError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            CompError::Fcs(e) => Some(e),
            CompError::Cache(e) => Some(e),
            _ => None,
        }
    }
}

impl From<FcsError> for CompError {
    fn from(e: FcsError) -> Self {
        CompError::Fcs(e)
    }
}

impl From<CacheError> for CompError {
    fn from(e: CacheError) -> Self {
        CompError::Cache(e)
    }
}
