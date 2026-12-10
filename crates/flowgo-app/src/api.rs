//! The one door between the interface and the engine.
//!
//! The interface sends a command name and JSON arguments and gets JSON or a
//! [`Frame`] back. The Tauri shell and the test host both call
//! [`dispatch`], so a command added here is reachable from the app and from
//! the browser tests without any other change.
//!
//! | Command | Arguments | Reply |
//! |---|---|---|
//! | `app.info` | | [`AppInfo`](crate::AppInfo) |
//! | `memory.stats` | | [`MemoryReport`](crate::MemoryReport) |
//! | `workspace.state` | | [`WorkspaceState`](crate::WorkspaceState) |
//! | `workspace.create` | `path` | `WorkspaceState` |
//! | `workspace.open` | `path` | `WorkspaceState` |
//! | `workspace.close` | | `WorkspaceState` |
//! | `recent.forget` | `path` | list of [`Recent`](crate::Recent) |
//! | `samples.list` | | list of [`SampleRow`](crate::SampleRow) |
//! | `samples.add` | `paths` | [`AddReport`](crate::AddReport) |
//! | `samples.remove` | `ids` | [`StepReport`](crate::StepReport) |
//! | `panel.get` | `id` | [`PanelRecord`](crate::PanelRecord) |
//! | `history.undo` | | `StepReport` |
//! | `history.redo` | | `StepReport` |
//! | `history.list` | `limit` (optional) | list of [`HistoryRow`](crate::HistoryRow) |
//! | `plot.density` | `sample`, `x`, `y`, `bins` (optional) | [`Frame`] |

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::error::AppError;
use crate::plot::Frame;
use crate::session::Session;

/// What a command sends back.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    /// A small result, as JSON.
    Json(Value),
    /// Numbers in bulk, such as the counts of a plot.
    Frame(Frame),
}

#[derive(Deserialize)]
struct PathArgs {
    path: PathBuf,
}

#[derive(Deserialize)]
struct PathsArgs {
    paths: Vec<PathBuf>,
}

#[derive(Deserialize)]
struct IdsArgs {
    ids: Vec<u64>,
}

#[derive(Deserialize)]
struct IdArgs {
    id: String,
}

#[derive(Deserialize)]
struct HistoryArgs {
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Deserialize)]
struct DensityArgs {
    sample: u64,
    x: usize,
    y: usize,
    #[serde(default)]
    bins: Option<u32>,
}

fn args<T: DeserializeOwned>(value: Value) -> Result<T, AppError> {
    // A command without arguments may be sent with none at all.
    let value = if value.is_null() {
        Value::Object(Default::default())
    } else {
        value
    };
    Ok(serde_json::from_value(value)?)
}

fn json<T: serde::Serialize>(value: T) -> Result<Reply, AppError> {
    Ok(Reply::Json(serde_json::to_value(value)?))
}

/// Runs one command of the interface.
///
/// A fault inside a command is caught here and comes back as an error with
/// the code `internal`, so a bug in one feature cannot stop the app. The
/// workspace file is safe in that case too: an edit that did not finish was
/// never written.
pub fn dispatch(session: &Session, command: &str, arguments: Value) -> Result<Reply, AppError> {
    catch_unwind(AssertUnwindSafe(|| route(session, command, arguments))).unwrap_or_else(|_| {
        Err(AppError::internal(format!(
            "FlowGo hit a fault while running {command}. Your workspace is safe: every finished step is on disk."
        )))
    })
}

fn route(session: &Session, command: &str, arguments: Value) -> Result<Reply, AppError> {
    match command {
        "app.info" => json(session.info()?),
        "memory.stats" => json(session.memory()),
        "workspace.state" => json(session.state()?),
        "workspace.create" => json(session.create_workspace(&args::<PathArgs>(arguments)?.path)?),
        "workspace.open" => json(session.open_workspace(&args::<PathArgs>(arguments)?.path)?),
        "workspace.close" => json(session.close_workspace()?),
        "recent.forget" => json(session.forget_recent(&args::<PathArgs>(arguments)?.path)),
        "samples.list" => json(session.samples()?),
        "samples.add" => json(session.add_samples(&args::<PathsArgs>(arguments)?.paths)?),
        "samples.remove" => json(session.remove_samples(&args::<IdsArgs>(arguments)?.ids)?),
        "panel.get" => json(&*session.panel(&args::<IdArgs>(arguments)?.id)?),
        "history.undo" => json(session.undo()?),
        "history.redo" => json(session.redo()?),
        "history.list" => json(session.history(args::<HistoryArgs>(arguments)?.limit.unwrap_or(100))?),
        "plot.density" => {
            let a: DensityArgs = args(arguments)?;
            Ok(Reply::Frame(session.density(
                a.sample,
                a.x,
                a.y,
                a.bins.unwrap_or(256),
            )?))
        }
        other => Err(AppError::invalid(format!("FlowGo has no command named {other}."))),
    }
}
