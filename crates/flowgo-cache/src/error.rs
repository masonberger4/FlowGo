//! The cache's error type.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use flowgo_fcs::FcsError;

use crate::budget::BudgetError;

/// Anything that can go wrong in the cache. No error leaves the cache in a
/// state that needs repair: a failed build leaves no file behind, and a file
/// that fails its checks is deleted and built again on the next request.
#[derive(Debug)]
#[non_exhaustive]
pub enum CacheError {
    /// The operating system refused something.
    Io {
        /// The file or folder involved.
        path: PathBuf,
        /// What the system reported.
        source: io::Error,
    },
    /// The FCS file could not be read.
    Fcs(FcsError),
    /// The memory budget refused the bytes the operation needs.
    Budget(BudgetError),
    /// The folder holds other files and no cache marker, so the cache will
    /// not write to it or delete from it.
    NotACache(PathBuf),
    /// The columns asked for do not fit under the cache's size cap, even
    /// after every cache file that is not in use was deleted.
    CapTooSmall {
        /// Bytes the new columns need.
        needed: u64,
        /// The cap in bytes.
        cap: u64,
    },
    /// A cache file is damaged. It is deleted when nothing else uses it.
    Corrupt {
        /// The damaged file.
        path: PathBuf,
        /// What was wrong.
        reason: String,
    },
    /// A request that does not match the data, such as a parameter index past
    /// the last parameter.
    Invalid(String),
}

impl CacheError {
    pub(crate) fn io(path: &Path, source: io::Error) -> CacheError {
        CacheError::Io {
            path: path.to_path_buf(),
            source,
        }
    }

    pub(crate) fn corrupt(path: &Path, reason: impl Into<String>) -> CacheError {
        CacheError::Corrupt {
            path: path.to_path_buf(),
            reason: reason.into(),
        }
    }
}

impl fmt::Display for CacheError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CacheError::Io { path, source } => write!(f, "{}: {source}", path.display()),
            CacheError::Fcs(e) => write!(f, "{e}"),
            CacheError::Budget(e) => write!(f, "{e}"),
            CacheError::NotACache(path) => write!(
                f,
                "{} holds other files and is not a FlowGo cache folder; choose an empty folder",
                path.display()
            ),
            CacheError::CapTooSmall { needed, cap } => write!(
                f,
                "{needed} bytes of columns do not fit under the cache size cap of {cap} bytes"
            ),
            CacheError::Corrupt { path, reason } => {
                write!(f, "{}: damaged cache file: {reason}", path.display())
            }
            CacheError::Invalid(what) => write!(f, "{what}"),
        }
    }
}

impl std::error::Error for CacheError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            CacheError::Io { source, .. } => Some(source),
            CacheError::Fcs(e) => Some(e),
            CacheError::Budget(e) => Some(e),
            _ => None,
        }
    }
}

impl From<FcsError> for CacheError {
    fn from(e: FcsError) -> Self {
        CacheError::Fcs(e)
    }
}

impl From<BudgetError> for CacheError {
    fn from(e: BudgetError) -> Self {
        CacheError::Budget(e)
    }
}
