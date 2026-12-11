//! FlowJo workspaces in and out of the app.
//!
//! * [`Session::flowjo_inspect`](crate::Session::flowjo_inspect) reads a `.wsp` file and finds the FCS file
//!   of each of its samples, without changing anything.
//! * [`Session::flowjo_import`](crate::Session::flowjo_import) brings its samples, gates, axis scales,
//!   matrices, groups and layouts into the open FlowGo workspace as one step of undo.
//! * [`Session::flowjo_save`](crate::Session::flowjo_save) writes the open FlowGo workspace as a `.wsp`
//!   file for FlowJo.
//!
//! # What the workspace remembers
//!
//! An import leaves these kinds of small objects in the workspace file,
//! next to the samples and gates it makes:
//!
//! * [`ORIGIN_KIND`]: the FlowJo workspace that was imported, by path and
//!   size.
//! * [`LINK_KIND`], one per imported sample under the sample's id: which
//!   sample of that workspace it is, and which population of it each
//!   imported population is.
//! * [`GROUP_LINK_KIND`], one per imported group under the group's id:
//!   which group of that workspace it is, and the group as it was
//!   imported.
//! * [`LAYOUT_LINK_KIND`], one per imported layout under the layout's id:
//!   which layout of that workspace it is, the layout as it was imported,
//!   and where its plots and layers are in the file.
//! * [`TABLE_LINK_KIND`], one per imported table under the table's id:
//!   which table of that workspace it is, the table as it was imported,
//!   and which of FlowJo's columns each of its columns is.
//!
//! With them a save can start from the file FlowJo wrote and replace only
//! what was changed in FlowGo, so untouched tables, groups and layouts,
//! plot settings and the samples whose FCS files were not found go back to
//! FlowJo exactly as it wrote them. Without them (a workspace made in FlowGo, or one whose
//! FlowJo file is gone) the workspace is written whole.
//!
//! The FlowJo file itself is never written to.

mod export;
mod gatingml;
mod groups;
mod import;
mod layouts;
mod locate;
mod tables;

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{AppError, file_name};

pub use export::{FlowJoSaveReport, SaveArgs};
pub use gatingml::{GatingMlExportArgs, GatingMlExported, GatingMlImportArgs, GatingMlImported};
pub use groups::{GROUP_LINK_KIND, GroupLink};
pub use import::{
    ImportArgs, ImportReport, InspectArgs, WspGroupRow, WspPopulationRow, WspPreview, WspSampleRow,
};
pub use layouts::{LAYOUT_LINK_KIND, LayoutLink, PlotLink};
pub use tables::{TABLE_LINK_KIND, TableLink};

/// The journal kind of a FlowJo workspace that was imported. The id is a
/// decimal number of the workspace's own.
pub const ORIGIN_KIND: &str = "flowjo.origin";

/// The journal kind that ties an imported sample to its sample in the
/// FlowJo workspace. The id is the sample's id.
pub const LINK_KIND: &str = "flowjo.sample";

/// The FlowJo workspace an import read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OriginRecord {
    /// The version of this record's layout. Currently 1.
    pub v: u32,
    /// The `.wsp` file, as an absolute path.
    pub path: String,
    /// Its name without the folder and the extension.
    pub name: String,
    /// Its size in bytes when it was read. A file of another size is not
    /// the file that was imported.
    pub bytes: u64,
}

/// Which sample of a FlowJo workspace a FlowGo sample was imported from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SampleLink {
    /// The version of this record's layout. Currently 1.
    pub v: u32,
    /// The id of the [`OriginRecord`].
    pub origin: u64,
    /// FlowJo's `sampleID`.
    pub sample: String,
    /// Each imported population: its id in FlowGo, and its place in the
    /// sample's populations as the reader lists them.
    pub populations: Vec<(u64, usize)>,
    /// The id of the matrix the import stored for the sample, when the
    /// sample had one.
    #[serde(default)]
    pub matrix: Option<u64>,
}

/// A workspace file that could not be read as FlowJo's.
fn unreadable(path: &Path, error: &flowgo_wsp::WspError) -> AppError {
    AppError::new(
        "flowjo",
        format!(
            "{} could not be read as a FlowJo workspace: {error}",
            file_name(path)
        ),
    )
}

/// The name of a workspace file without its folder and extension.
fn stem(path: &Path) -> String {
    path.file_stem().map_or_else(
        || "FlowJo workspace".to_owned(),
        |s| s.to_string_lossy().into_owned(),
    )
}
