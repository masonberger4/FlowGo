//! The journal's error type.

use std::error::Error;
use std::fmt;
use std::path::{Path, PathBuf};

/// What a command returns when it cannot do its edit. Any error type fits.
pub type CommandError = Box<dyn Error + Send + Sync + 'static>;

/// Anything that can go wrong in the workspace file.
///
/// No error leaves the file half changed. An edit, an undo or a redo that
/// fails is rolled back as a whole, so the file holds what it held before
/// the call.
#[derive(Debug)]
#[non_exhaustive]
pub enum JournalError {
    /// The database engine or the operating system refused something, such
    /// as a full disk or a folder that cannot be written.
    Storage {
        /// The workspace file.
        path: PathBuf,
        /// What was reported.
        source: Box<dyn Error + Send + Sync + 'static>,
    },
    /// The file exists and is not a FlowGo workspace. It is left untouched.
    NotAWorkspace(PathBuf),
    /// The file was written by a newer FlowGo than this one. It is left
    /// untouched.
    NewerFormat {
        /// The workspace file.
        path: PathBuf,
        /// The format version the file carries.
        found: i64,
        /// The newest format version this build reads.
        supported: i64,
    },
    /// Another program holds the file and did not let go in time.
    Busy(PathBuf),
    /// The file was changed through another handle since this handle last
    /// looked, so what the caller holds in memory may be out of date. Call
    /// [`WorkspaceFile::refresh`](crate::WorkspaceFile::refresh), load the
    /// objects again and repeat the call.
    ChangedElsewhere {
        /// The revision this handle expected.
        expected: u64,
        /// The revision the file is at.
        found: u64,
    },
    /// An object does not hold what the journal says it should, so the step
    /// was not undone or redone. Only a change made to the file outside the
    /// journal can cause this.
    Diverged {
        /// The journal entry being undone or redone.
        seq: u64,
        /// The kind of the object.
        kind: String,
        /// The id of the object.
        id: String,
    },
    /// The file failed its checks.
    Damaged {
        /// The workspace file.
        path: PathBuf,
        /// What was found.
        reason: String,
    },
    /// The command itself failed. Nothing it did was kept.
    Command(CommandError),
    /// A request that makes no sense, such as an empty kind.
    Invalid(String),
}

impl JournalError {
    pub(crate) fn storage(path: &Path, source: rusqlite::Error) -> JournalError {
        use rusqlite::ErrorCode;
        match source.sqlite_error_code() {
            Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => {
                JournalError::Busy(path.to_path_buf())
            }
            Some(ErrorCode::NotADatabase) => JournalError::NotAWorkspace(path.to_path_buf()),
            _ => JournalError::Storage {
                path: path.to_path_buf(),
                source: Box::new(source),
            },
        }
    }

    pub(crate) fn damaged(path: &Path, reason: impl Into<String>) -> JournalError {
        JournalError::Damaged {
            path: path.to_path_buf(),
            reason: reason.into(),
        }
    }

    pub(crate) fn invalid(reason: impl Into<String>) -> JournalError {
        JournalError::Invalid(reason.into())
    }
}

impl fmt::Display for JournalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            JournalError::Storage { path, source } => {
                write!(f, "workspace {}: {source}", path.display())
            }
            JournalError::NotAWorkspace(path) => {
                write!(f, "{} is not a FlowGo workspace", path.display())
            }
            JournalError::NewerFormat {
                path,
                found,
                supported,
            } => write!(
                f,
                "workspace {} has format version {found}, and this FlowGo reads up to version {supported}",
                path.display()
            ),
            JournalError::Busy(path) => {
                write!(f, "workspace {} is in use by another program", path.display())
            }
            JournalError::ChangedElsewhere { expected, found } => write!(
                f,
                "the workspace was changed elsewhere (expected revision {expected}, found {found})"
            ),
            JournalError::Diverged { seq, kind, id } => write!(
                f,
                "journal entry {seq} does not match the stored object {kind}/{id}"
            ),
            JournalError::Damaged { path, reason } => {
                write!(f, "workspace {} is damaged: {reason}", path.display())
            }
            JournalError::Command(source) => write!(f, "the edit failed: {source}"),
            JournalError::Invalid(reason) => write!(f, "invalid request: {reason}"),
        }
    }
}

impl Error for JournalError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            JournalError::Storage { source, .. } => Some(source.as_ref()),
            JournalError::Command(source) => Some(source.as_ref()),
            _ => None,
        }
    }
}
