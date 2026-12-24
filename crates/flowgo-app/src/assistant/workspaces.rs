//! The tools that open and make workspaces.
//!
//! A workspace has no save step, so closing one loses nothing that is in
//! it. The person may still be at work in it, so a step that closes it
//! waits for their yes ([`closes`]), and a map that is being computed for
//! it stops the step.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use super::plates::{shortened, text_of};
use crate::flowjo::ImportArgs;
use crate::session::{WORKSPACE_EXTENSION, same_file};
use crate::{AppError, Session, WorkspaceState};

/// The path in `key`, which must be a full one: a short one would be looked
/// for in FlowGo's own folder.
fn path_in(arguments: &Map<String, Value>, key: &str, extension: &str) -> Result<PathBuf, AppError> {
    let path = PathBuf::from(text_of(arguments, key).unwrap_or_default());
    if !path.is_absolute() {
        return Err(AppError::invalid(format!(
            "{key} must be a full path ending in .{extension}."
        )));
    }
    Ok(path)
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .is_some_and(|there| there.eq_ignore_ascii_case(extension))
}

/// The workspace file `open_workspace` is for.
fn to_open(arguments: &Map<String, Value>) -> Result<PathBuf, AppError> {
    let path = path_in(arguments, "path", WORKSPACE_EXTENSION)?;
    if has_extension(&path, "wsp") {
        return Err(AppError::invalid(
            "That is a FlowJo workspace. Call create_workspace with a new .flowgo path and this file as from_flowjo.",
        ));
    }
    if !has_extension(&path, WORKSPACE_EXTENSION) {
        return Err(AppError::invalid(format!(
            "A FlowGo workspace ends in .{WORKSPACE_EXTENSION}."
        )));
    }
    if !path.is_file() {
        return Err(AppError::not_found(format!(
            "{} was not found. list_workspaces shows the ones opened before.",
            path.display()
        )));
    }
    Ok(path)
}

/// The file `create_workspace` makes, and the FlowJo file it brings in.
fn to_create(arguments: &Map<String, Value>) -> Result<(PathBuf, Option<PathBuf>), AppError> {
    let mut path = path_in(arguments, "path", WORKSPACE_EXTENSION)?;
    if !has_extension(&path, WORKSPACE_EXTENSION) {
        // Added, not set: "Plate 1.2" keeps its whole name.
        path.as_mut_os_string().push(format!(".{WORKSPACE_EXTENSION}"));
    }
    if path.exists() {
        return Err(AppError::new(
            "exists",
            format!(
                "{} already exists, and FlowGo does not replace a workspace. Open it with open_workspace, or ask the person for another name.",
                path.display()
            ),
        ));
    }
    if !path.parent().is_some_and(Path::is_dir) {
        return Err(AppError::not_found(format!(
            "There is no folder for {}. Ask the person where the workspace goes.",
            path.display()
        )));
    }
    let from = match text_of(arguments, "from_flowjo") {
        None => None,
        Some(_) => {
            let from = path_in(arguments, "from_flowjo", "wsp")?;
            if !from.is_file() {
                return Err(AppError::not_found(format!("{} was not found.", from.display())));
            }
            Some(from)
        }
    };
    Ok((path, from))
}

/// Why the step waits for the person's yes: it closes the workspace they
/// have open. `None` when it closes none, and when it will fail anyway, so
/// that nobody is asked about a step that cannot run.
pub fn closes(session: &Session, tool: &str, arguments: &Map<String, Value>) -> Option<String> {
    let state = session.state().ok().filter(|state| state.open)?;
    let next = match tool {
        "open_workspace" => to_open(arguments).ok()?,
        _ => to_create(arguments).ok()?.0,
    };
    let (path, name) = (state.path?, state.name?);
    if same_file(Path::new(&path), &next) || busy(session).is_err() {
        return None;
    }
    Some(format!(
        "{name} is open and would be closed. Everything in it is saved in {path}; what is only on the screen, such as a preview that was not applied, goes."
    ))
}

/// An error while a map is being computed for the open workspace: opening
/// another one would throw the run away.
fn busy(session: &Session) -> Result<(), AppError> {
    let run = session.embed_status();
    if run.running {
        return Err(AppError::invalid(format!(
            "FlowGo is computing {} for the open workspace, and opening another one would lose it. Try again when it is done.",
            if run.method.is_empty() {
                "a map"
            } else {
                run.method.as_str()
            }
        )));
    }
    Ok(())
}

fn summary(state: &WorkspaceState) -> Value {
    json!({ "name": state.name, "path": state.path, "samples": state.samples, "events": state.events })
}

/// The reply of a step that opened a workspace.
fn opened(session: &Session, before: &WorkspaceState) -> Result<Value, AppError> {
    let now = session.state()?;
    if before.open && before.path == now.path {
        return Ok(json!({ "open": summary(&now), "note": "It was open already." }));
    }
    let mut reply = json!({
        "open": summary(&now),
        "note": "Sample, table and matrix ids start again in every workspace: get new ones before the next step.",
    });
    if before.open {
        reply["closed"] = json!({ "name": before.name, "path": before.path });
    }
    if let Some(label) = session.assistant.end_job() {
        reply["ended_job"] = json!(label);
    }
    Ok(reply)
}

/// `list_workspaces`.
pub fn list(session: &Session) -> Value {
    let open = session.state().ok().filter(|state| state.open);
    json!({
        "open": open.as_ref().map(summary),
        "opened_before": session
            .recent()
            .iter()
            .map(|entry| json!({ "name": entry.name, "path": entry.path, "file_is_there": entry.exists }))
            .collect::<Vec<_>>(),
    })
}

/// `open_workspace`.
pub fn open(session: &Session, arguments: &Map<String, Value>) -> Result<Value, AppError> {
    let path = to_open(arguments)?;
    let before = session.state()?;
    if !before
        .path
        .as_ref()
        .is_some_and(|open| same_file(Path::new(open), &path))
    {
        busy(session)?;
        session.open_workspace(&path)?;
    }
    opened(session, &before)
}

/// `create_workspace`.
pub fn create(session: &Session, arguments: &Map<String, Value>) -> Result<Value, AppError> {
    let (path, from) = to_create(arguments)?;
    busy(session)?;
    let before = session.state()?;
    let Some(from) = from else {
        session.create_workspace(&path)?;
        return opened(session, &before);
    };
    let folders = match arguments.get("fcs_folders") {
        None | Some(Value::Null) => Vec::new(),
        Some(folders) => serde_json::from_value(folders.clone())?,
    };
    let report = session.flowjo_import(&ImportArgs {
        path: from,
        folders,
        target: Some(path),
    })?;
    let mut reply = opened(session, &before)?;
    reply["from_flowjo"] = json!({
        "samples": report.added.len(),
        "populations": report.populations,
        "matrices": report.matrices,
        "groups": report.groups,
        "tables": report.tables,
        "layouts": report.layouts,
        "samples_left_out": {
            "count": report.skipped.len(),
            "list": shortened(report.skipped.iter().map(|entry| json!(entry)).collect(), 4_000),
        },
        "other_things_left_out": {
            "count": report.left_out_total,
            "list": shortened(report.left_out.iter().map(|line| json!(line)).collect(), 4_000),
        },
    });
    Ok(reply)
}
