//! The error the interface sees.

use std::error::Error;
use std::fmt;
use std::path::Path;

use flowgo_analysis::AnalysisError;
use flowgo_cache::CacheError;
use flowgo_fcs::FcsError;
use flowgo_journal::JournalError;
use serde::Serialize;

/// Something the engine could not do, as a short code the interface can
/// branch on and a sentence it can show as it is.
///
/// No error leaves a workspace half changed: every edit goes through the
/// journal, which rolls a failed edit back as a whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppError {
    /// A stable, lower-case code such as `no_workspace` or `not_found`.
    pub code: &'static str,
    /// A full sentence for the person using FlowGo.
    pub message: String,
}

impl AppError {
    /// An error with a code and a message.
    pub fn new(code: &'static str, message: impl Into<String>) -> AppError {
        // Messages taken from the reader, the cache or the system do not all
        // end as a sentence, and the interface shows them as they are.
        let mut message = message.into();
        if !message.ends_with(['.', '!', '?']) {
            message.push('.');
        }
        AppError { code, message }
    }

    /// A request that makes no sense, such as a missing argument.
    pub fn invalid(message: impl Into<String>) -> AppError {
        AppError::new("invalid", message)
    }

    /// Something that was asked for by id or path and is not there.
    pub fn not_found(message: impl Into<String>) -> AppError {
        AppError::new("not_found", message)
    }

    /// A command that needs an open workspace was sent without one.
    pub fn no_workspace() -> AppError {
        AppError::new("no_workspace", "No workspace is open.")
    }

    /// A command was meant for a workspace that is not the open one.
    pub fn other_workspace() -> AppError {
        AppError::new(
            "other_workspace",
            "Another workspace was opened in the meantime, so this was not done. Nothing was changed.",
        )
    }

    /// A bug in the engine that was caught before it could stop the app.
    pub fn internal(message: impl Into<String>) -> AppError {
        AppError::new("internal", message)
    }

    /// An FCS file that could not be read, named in the message.
    pub fn fcs(path: &Path, error: &FcsError) -> AppError {
        AppError::new("fcs", format!("{} could not be read: {error}", file_name(path)))
    }
}

/// The last part of a path, for messages.
pub(crate) fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for AppError {}

impl From<JournalError> for AppError {
    fn from(error: JournalError) -> AppError {
        match &error {
            JournalError::NotAWorkspace(path) => AppError::new(
                "not_a_workspace",
                format!(
                    "{} is not a FlowGo workspace. It was left untouched.",
                    file_name(path)
                ),
            ),
            JournalError::NewerFormat { path, .. } => AppError::new(
                "newer_format",
                format!(
                    "{} was saved by a newer FlowGo than this one. It was left untouched.",
                    file_name(path)
                ),
            ),
            JournalError::Busy(path) => AppError::new(
                "busy",
                format!("{} is in use by another program.", file_name(path)),
            ),
            JournalError::ChangedElsewhere { .. } => AppError::new(
                "changed_elsewhere",
                "The workspace was changed in another FlowGo window. It has been loaded again; repeat the last step.",
            ),
            JournalError::Command(inner) => match inner.downcast_ref::<AppError>() {
                Some(app) => app.clone(),
                None => AppError::new("command", inner.to_string()),
            },
            JournalError::Invalid(message) => AppError::invalid(message.clone()),
            JournalError::Damaged { .. } | JournalError::Diverged { .. } => {
                AppError::new("damaged", error.to_string())
            }
            _ => AppError::new("storage", error.to_string()),
        }
    }
}

impl From<CacheError> for AppError {
    fn from(error: CacheError) -> AppError {
        match &error {
            CacheError::Budget(_) => AppError::new(
                "memory",
                format!("The engine's memory budget is in use by other work: {error}"),
            ),
            _ => AppError::new("cache", error.to_string()),
        }
    }
}

impl From<AnalysisError> for AppError {
    fn from(error: AnalysisError) -> AppError {
        match error {
            AnalysisError::Journal(inner) => inner.into(),
            AnalysisError::Cache(inner) => inner.into(),
            AnalysisError::Gate(inner) => inner.into(),
            AnalysisError::Invalid(why) => AppError::invalid(format!("That cannot be done: {why}.")),
            AnalysisError::Stored { .. } => AppError::new("damaged", format!("{error}.")),
            other => AppError::new("gating", format!("{other}.")),
        }
    }
}

impl From<serde_json::Error> for AppError {
    fn from(error: serde_json::Error) -> AppError {
        AppError::invalid(format!("The request could not be read: {error}"))
    }
}
