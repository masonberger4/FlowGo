//! Reads the workspaces FlowJo 10 writes (`.wsp`) into FlowGo.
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
//! # Tables
//!
//! [`Table::definition`] turns a table of FlowJo's table editor into a
//! `flowgo_table::TableDefinition`: the same columns under the same
//! headers. [`Workspace::table_samples`] gives the samples it has a row
//! for, in FlowJo's order, and [`Binder::bind_for_table`] binds each with
//! the parameters the table's columns need. Together they export a
//! workspace's table as FlowJo would:
//!
//! ```no_run
//! use flowgo_table::{TableOptions, TableRun, XlsxFile};
//! use flowgo_wsp::{Binder, read_file};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let workspace = read_file("experiment.wsp")?;
//! let mut binder = Binder::new();
//! for table in workspace.tables() {
//!     let import = table.definition();
//!     // import.left_out lists what FlowGo cannot compute, formula columns for now.
//!     let file = XlsxFile::create(format!("{}.xlsx", table.name()))?;
//!     let mut run = TableRun::start(&import.definition, TableOptions::default(), file)?;
//!     for sample in workspace.table_samples(&table) {
//!         let names = workspace.parameter_names(sample);
//!         let binding = binder.bind_for_table(sample, &names, &import.definition);
//!         // Load the events of binding.parameters and hand them to
//!         // run.add_sample with binding.tree and binding.scales.
//!     }
//!     run.finish()?;
//! }
//! # Ok(())
//! # }
//! ```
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
//! # Writing back
//!
//! Every part of the model carries the [`Span`] of the file it came from.
//! [`rewrite`] copies the file with chosen spans replaced, so a workspace
//! can go back to FlowJo with everything FlowGo did not edit byte for byte
//! as FlowJo wrote it. Writing the XML of an edited gate is not here yet.
//!
//! # What has been checked
//!
//! Read with this crate and evaluated with `flowgo_gate`, three workspaces
//! written by FlowJo 10.10.1 (two BD FACSDiscover A8 plates and two Bio-Rad
//! ZE5 plates) give the event count FlowJo stored for every population and
//! the value it stored for every statistic. See `tests/private_workspaces.rs`.
//!
//! The four tables of the two A8 workspaces, exported this way, have been
//! compared with the Excel files FlowJo exported from them, cell by cell.
//! See `tests/private_tables.rs`. Those tables hold frequencies of the
//! parent and geometric means. **Not checked against FlowJo**: a keyword
//! column, a frequency of a named ancestor and a percentile. FlowJo writes
//! `keyword`, `ancestor` and `percentile` attributes on a column, but no
//! table on hand has one filled in.
//!
//! Read from FlowJo's format as described by open-source readers, but **not
//! checked against FlowJo**, because no workspace on hand holds them:
//! ellipse gates, quadrant gates, inverted gates, boolean nodes and the
//! path format of their dependents. `CurlyQuad` gates are kept but not
//! evaluated. Elements are told apart by local name; namespaces are not
//! resolved.

mod bind;
mod error;
mod model;
mod read;
mod relink;
mod rewrite;
mod table;
mod xml;

pub use bind::{Binder, Binding, BoundStatistic, statistic_key};
pub use error::WspError;
pub use model::{
    AxisTransform, Criterion, Cytometer, GateDef, GateDimension, GateShape, Group, Layout, LayoutChart,
    Matrix, Note, ParameterName, PopulationKind, PopulationNode, Sample, Section, Span, StatisticDef, Table,
    TableColumn, TransformDef, Workspace, XmlNode,
};
pub use read::{ReadOptions, read, read_file, read_keywords, read_with};
pub use relink::{FileIdentity, Link, link, relink};
pub use rewrite::{Edit, copy, rewrite};
pub use table::{LeftOutColumn, TableImport};
