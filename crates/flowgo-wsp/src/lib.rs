//! Reads the workspaces FlowJo 10 writes (`.wsp`) into FlowGo, and writes
//! them back for FlowJo.
//!
//! A FlowJo workspace is one XML file with no published schema. It holds
//! the samples and where their FCS files were, the groups, every sample's
//! gates and axis scales, compensation and spectral matrices, statistics
//! with the values FlowJo computed, tables, layouts and window positions.
//! Most of its bytes are a copy of every FCS file's keywords.
//!
//! ```no_run
//! use flowgo_wsp::{Binder, read_file};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let workspace = read_file("experiment.wsp")?;
//! let mut binder = Binder::new();
//! for sample in &workspace.samples {
//!     // Gates name parameters; the engine numbers them.
//!     let names = workspace.parameter_names(sample);
//!     let binding = binder.bind(sample, &names);
//!     println!("{}: {} populations", sample.name, binding.tree.len());
//!     // binding.tree.evaluate(&binding.scales, &mut events) gives the counts,
//!     // and sample.populations[i].count is what FlowJo stored.
//! }
//! # Ok(())
//! # }
//! ```
//!
//! # What is read
//!
//! * [`Workspace::samples`]: each [`Sample`] with its gating tree
//!   ([`PopulationNode`]: polygon, rectangle, range, quadrant and ellipse
//!   gates, inverted gates and FlowJo's NOT, AND and OR nodes), its axis
//!   scales ([`AxisTransform`]), its matrix, its statistics with FlowJo's
//!   stored values, and what identifies its FCS file.
//! * [`Workspace::groups`], with their members in FlowJo's order and their
//!   own gates.
//! * [`Workspace::matrices`]: compensation and spectral matrices as
//!   `flowgo_comp::SpilloverMatrix`, each kept once however many samples
//!   repeat it.
//! * [`Workspace::cytometers`]: how FlowJo scales each cytometer's values,
//!   including the divisor of 10000 it applies to the Bio-Rad ZE5.
//! * [`Workspace::tables`] and [`Workspace::layouts`], and every other
//!   section, kept whole as [`XmlNode`]s. FlowGo does not draw layouts yet,
//!   but nothing FlowJo wrote is dropped.
//!
//! [`Binder`] turns a sample's tree into the gating engine's types.
//!
//! # Finding the FCS files
//!
//! A workspace records where each FCS file was on the computer that saved
//! it. That path is rarely still right, and file names cannot be trusted
//! either, because every plate of an experiment tends to reuse them
//! (`A01-Sample_001.fcs`). [`relink`] matches a sample to a file by what
//! FlowJo copied out of it ([`FileIdentity`]): the file's own `$FIL`, its
//! event count, date and start time, its plate and well. A file that was
//! renamed is still found, and two different files are never confused
//! because they share a name.
//!
//! # Memory
//!
//! The file is read once, front to back, through a buffer that holds one
//! tag at a time. The copied FCS keywords are not kept: the reader takes
//! the few that identify a file and name its parameters and lets the rest
//! go by. [`read_keywords`] reads a sample's keywords from the file when
//! they are wanted. Parameter lists, parameter names and axis scales are
//! shared between samples.
//!
//! # Saving for FlowJo
//!
//! Every part of the model carries the [`Span`] of the file it came from.
//! To save, clone the workspace, change the clone and hand both to
//! [`save`]: it writes new XML, in FlowJo's own style, for the elements
//! that differ and copies every other byte from the file, so layouts,
//! tables, plot settings and whatever FlowGo does not model go back to
//! FlowJo exactly as it wrote them. A moved gate replaces its `Gate`
//! element and nothing else.
//!
//! ```no_run
//! use std::fs::File;
//! use flowgo_wsp::{read_file, save};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let original = read_file("experiment.wsp")?;
//! let mut edited = original.clone();
//! edited.samples[0].populations[0].name = "Live cells".into();
//! let mut out = File::create("experiment edited.wsp")?;
//! // The last argument but one gives the FCS keywords of a new sample.
//! save(&mut File::open("experiment.wsp")?, &original, &edited, |_| Vec::new(), &mut out)?;
//! # Ok(())
//! # }
//! ```
//!
//! [`write_new`] writes a workspace made in FlowGo, with no file behind
//! it. [`audit`] writes every element of a file from the model and counts
//! the ones that do not come out as the file has them. [`rewrite`] is the
//! copy with spans replaced that [`save`] is built on.
//!
//! # What has been checked
//!
//! Read with this crate and evaluated with `flowgo_gate`, three workspaces
//! written by FlowJo 10.10.1 (two BD FACSDiscover A8 plates and two Bio-Rad
//! ZE5 plates) give the event count FlowJo stored for every population and
//! the value it stored for every statistic. See `tests/private_workspaces.rs`.
//!
//! Written from the model, every gate, statistic, axis scale, population,
//! sample and group element of those three workspaces comes out byte for
//! byte as FlowJo wrote it, an unedited save is identical to the file, and
//! the workspaces saved with an edit or written whole give the same counts
//! and statistics when read again. See `tests/private_save.rs`. **FlowJo
//! itself has not opened a workspace FlowGo wrote.**
//!
//! Read and written in FlowJo's format as described by open-source readers,
//! but **not checked against FlowJo**, because no workspace on hand holds
//! them: ellipse gates, rectangle and quadrant gates, inverted gates,
//! boolean nodes and the path format of their dependents, and matrices.
//! `CurlyQuad` gates are kept but neither evaluated nor written. Elements
//! are told apart by local name; namespaces are not resolved.

mod bind;
mod error;
mod model;
mod read;
mod relink;
mod rewrite;
mod save;
mod write;
mod xml;

pub use bind::{Binder, Binding, BoundStatistic, statistic_key};
pub use error::WspError;
pub use model::{
    AxisTransform, Criterion, Cytometer, GateDef, GateDimension, GateShape, Group, Layout, LayoutChart,
    ListSpan, Matrix, NodeSpans, Note, ParameterName, PopulationKind, PopulationNode, Sample, Section, Span,
    StatisticDef, Table, TableColumn, TransformDef, Workspace, XmlNode,
};
pub use read::{ReadOptions, read, read_file, read_keywords, read_with};
pub use relink::{FileIdentity, Link, link, relink};
pub use rewrite::{Edit, copy, rewrite};
pub use save::{Audit, Difference, SaveReport, audit, edits, save, write_new};
