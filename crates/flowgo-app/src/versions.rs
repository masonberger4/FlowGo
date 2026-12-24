//! Named versions of the open workspace, and "Save a copy…".
//!
//! The versions are in the workspace file: see `flowgo-journal`. Going back
//! to one is a step of undo like any other, and what the workspace was
//! until then is kept as a version of its own.

use std::path::Path;

use flowgo_journal::{JournalError, Version, WorkspaceFile};
use serde::{Deserialize, Serialize};

use crate::error::{AppError, file_name};
use crate::session::{Open, Session, WorkspaceState, run, same_file, seen};

/// One saved version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VersionRow {
    /// The version's number.
    pub id: u64,
    /// The name it was saved under.
    pub name: String,
    /// When it was saved, in milliseconds since 1970-01-01 UTC.
    pub at_unix_ms: i64,
    /// Whether FlowGo saved it by itself before going back to another.
    pub automatic: bool,
    /// Whether nothing was edited since it was saved or gone back to.
    pub current: bool,
}

impl From<Version> for VersionRow {
    fn from(version: Version) -> VersionRow {
        VersionRow {
            id: version.id,
            name: version.name,
            at_unix_ms: version.at_unix_ms,
            automatic: version.automatic,
            current: version.current,
        }
    }
}

/// What `versions.save` takes.
#[derive(Debug, Clone, Deserialize)]
pub struct SaveVersion {
    /// The version's name.
    pub name: String,
}

/// What `versions.restore` and `versions.remove` take.
#[derive(Debug, Clone, Deserialize)]
pub struct PickVersion {
    /// The version's number.
    pub id: u64,
}

/// What going back to a version did.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WentBackReport {
    /// Whether anything changed. Nothing does when the workspace is already
    /// the same as the version.
    pub done: bool,
    /// The version that keeps what the workspace was before. `None` when a
    /// version held exactly that already.
    pub kept: Option<VersionRow>,
    /// The workspace after the step.
    pub state: WorkspaceState,
}

/// What `workspace.copy` wrote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CopySaved {
    /// The copy.
    pub path: String,
}

impl Session {
    /// The saved versions of the open workspace, newest first.
    pub fn versions(&self) -> Result<Vec<VersionRow>, AppError> {
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        open.check_meant()?;
        rows(open)
    }

    /// Saves the workspace as it is now as a named version.
    pub fn save_version(&self, args: &SaveVersion) -> Result<Vec<VersionRow>, AppError> {
        if args.name.trim().is_empty() {
            return Err(AppError::invalid("Give the version a name."));
        }
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        open.check_meant()?;
        let saved = open.file.save_version(&args.name);
        seen(open, saved)?;
        rows(open)
    }

    /// Removes a version for good.
    pub fn remove_version(&self, args: &PickVersion) -> Result<Vec<VersionRow>, AppError> {
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        open.check_meant()?;
        let removed = open.file.remove_version(args.id);
        seen(open, removed)?;
        rows(open)
    }

    /// Goes back to a version, as one step of undo.
    pub fn go_back_to_version(&self, args: &PickVersion) -> Result<WentBackReport, AppError> {
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        if !open.file.versions()?.iter().any(|version| version.id == args.id) {
            return Err(AppError::not_found(
                "This version is not in the workspace any more.",
            ));
        }
        let mut kept = None;
        let step = run(open, |file: &mut WorkspaceFile| -> Result<_, JournalError> {
            Ok(file.go_back_to(args.id)?.map(|went| {
                kept = went.kept;
                went.step
            }))
        })?;
        Ok(WentBackReport {
            done: step.is_some(),
            kept: kept.map(VersionRow::from),
            state: open.state()?,
        })
    }

    /// Writes the open workspace to a second file and stays in the first.
    /// A file that already exists is never replaced.
    pub fn copy_workspace(&self, path: &Path) -> Result<CopySaved, AppError> {
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        open.check_meant()?;
        if same_file(open.file.path(), path) {
            return Err(AppError::new(
                "exists",
                "This is the open workspace itself. Choose another name for the copy.",
            ));
        }
        if path.exists() {
            return Err(AppError::new(
                "exists",
                format!(
                    "{} already exists. Choose another name for the copy. FlowGo does not replace a workspace.",
                    file_name(path)
                ),
            ));
        }
        open.file.copy_to(path)?;
        Ok(CopySaved {
            path: path.display().to_string(),
        })
    }
}

fn rows(open: &Open) -> Result<Vec<VersionRow>, AppError> {
    Ok(open.file.versions()?.into_iter().map(VersionRow::from).collect())
}
