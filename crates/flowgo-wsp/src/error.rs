//! Errors of the workspace reader.

use std::fmt;
use std::io;

/// Why a workspace could not be read or written back.
#[derive(Debug)]
#[non_exhaustive]
pub enum WspError {
    /// The file could not be read or written.
    Io(io::Error),
    /// The file is not well-formed XML. `offset` is the byte the reader had
    /// reached.
    Xml {
        /// Where in the file, in bytes from its start.
        offset: u64,
        /// What is wrong there.
        message: String,
    },
    /// The file is XML but not a FlowJo workspace.
    NotAWorkspace(String),
    /// The file uses something this reader does not handle, such as an
    /// encoding other than UTF-8.
    Unsupported(String),
    /// A span or an edit does not fit the file it is applied to.
    Span(String),
}

impl WspError {
    pub(crate) fn xml(offset: u64, message: impl Into<String>) -> WspError {
        WspError::Xml {
            offset,
            message: message.into(),
        }
    }
}

impl fmt::Display for WspError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WspError::Io(e) => write!(f, "the workspace could not be read: {e}"),
            WspError::Xml { offset, message } => {
                write!(f, "the workspace is damaged at byte {offset}: {message}")
            }
            WspError::NotAWorkspace(what) => write!(f, "this is not a FlowJo workspace: {what}"),
            WspError::Unsupported(what) => write!(f, "the workspace cannot be read: {what}"),
            WspError::Span(what) => write!(
                f,
                "the workspace file does not match what was read from it: {what}"
            ),
        }
    }
}

impl std::error::Error for WspError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            WspError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for WspError {
    fn from(e: io::Error) -> WspError {
        WspError::Io(e)
    }
}
