//! FlowGo's statistics tables: what FlowJo's Table Editor makes, exported
//! to Excel and CSV.
//!
//! A table has one row per sample and one column per statistic of a
//! population, such as the frequency of `Cells/Single Cells/Live` in its
//! parent or the geometric mean of one of its parameters. The numbers come
//! from the gating engine, [`flowgo_gate`].
//!
//! # Example
//!
//! ```
//! use flowgo_gate::{Columns, Gate, GatingTree, PopulationId, Scale, Scales};
//! use flowgo_table::{
//!     ColumnDefinition, CsvSink, SampleInput, StatisticKind, TableDefinition, TableOptions, TableRun, no_keywords,
//! };
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! // The table: two columns about the population "Cells".
//! let table = TableDefinition::new("Cells")
//!     .with(ColumnDefinition::statistic("Cells", StatisticKind::FreqOfParent))
//!     .with(ColumnDefinition::statistic_of("Cells", StatisticKind::Mean, "FSC-A"));
//!
//! // One sample: its events, scales and gates.
//! let parameters = ["FSC-A".to_owned(), "SSC-A".to_owned()];
//! let fsc = vec![52_000.0, 61_000.0, 9_000.0, 70_500.0];
//! let ssc = vec![30_000.0, 41_000.0, 2_500.0, 250_000.0];
//! let mut events = Columns::new(vec![fsc, ssc])?;
//! let scales = Scales::new()
//!     .with(0, Scale::linear(0.0, 262_144.0)?)
//!     .with(1, Scale::linear(0.0, 262_144.0)?);
//! let mut tree = GatingTree::new();
//! let outline = vec![[40_000.0, 20_000.0], [80_000.0, 20_000.0], [80_000.0, 60_000.0], [40_000.0, 60_000.0]];
//! tree.add_gate(PopulationId(1), "Cells", None, Gate::polygon(0, 1, outline))?;
//!
//! // Samples go in one at a time, and each row goes straight to the file.
//! let mut run = TableRun::start(&table, TableOptions::default(), CsvSink::new(Vec::new()))?;
//! run.add_sample(SampleInput {
//!     name: "A01",
//!     tree: &tree,
//!     scales: &scales,
//!     parameters: &parameters,
//!     keywords: &no_keywords,
//!     source: &mut events,
//! })?;
//! let csv = String::from_utf8(run.finish()?.into_inner())?;
//!
//! let mut lines = csv.lines();
//! assert_eq!(lines.next(), Some(",Cells | Freq. of Parent,Cells | Mean (FSC-A)"));
//! assert_eq!(lines.next(), Some("A01,50.0 %,56500"));
//! # Ok(())
//! # }
//! ```
//!
//! # How it is put together
//!
//! * [`TableDefinition`] is the table as the user set it up: columns of
//!   [`ColumnDefinition`], each a [`StatisticKind`] of a population named
//!   by its path, or a keyword. It is plain data, so it can be stored,
//!   compared, undone and redone, and filled from a FlowJo workspace
//!   (`flowgo_wsp::Table::definition`).
//! * [`TableRun`] takes the samples one at a time, as [`SampleInput`]s. It
//!   finds each column's population and parameter in that sample by name,
//!   has the gating engine compute the statistics, and writes the row.
//! * A [`TableSink`] receives the rows: [`XlsxFile`], [`CsvFile`],
//!   [`CsvSink`] for any writer, or [`MemoryTable`].
//!
//! # Memory
//!
//! A run holds one row and three numbers per column, whatever the number of
//! samples. The exporters write each row out as it arrives. So a table of
//! a thousand samples takes the memory of a table of one, on top of what
//! the gating engine needs for the sample in hand.
//!
//! # What has been checked against FlowJo
//!
//! Four tables that FlowJo 10.10.1 exported to Excel from two workspaces
//! (96-well plates of BD FACSDiscover A8 data) are reproduced cell for cell
//! from the FCS files: headers, sample rows, the Mean and SD rows, and
//! which cells are numbers and which are text. That covers frequencies of
//! the parent and geometric means, and the number format described in
//! [`NumberStyle::FlowJo`] and the [`flowjo_number`] function.
//!
//! The check is `tests/private_tables.rs` of the `flowgo-wsp` crate, which
//! reads the tables and the samples from the workspaces themselves.
//!
//! **Not yet checked against FlowJo**, because no export on hand shows it:
//!
//! * The headers of every statistic other than those two and `Count`, of
//!   statistics of a whole sample, and of keyword columns.
//! * How FlowJo writes values below 0.1, negative values, counts above
//!   half a million, and the cell of a sample that lacks the population.
//! * FlowJo's CSV export. See [`CsvSink`].
//!
//! Formula columns are in [`formula`], from FlowJo's documentation only.

mod csv;
mod definition;
mod engine;
mod error;
mod file;
mod format;
pub mod formula;
mod long;
mod sink;
mod xlsx;

pub use csv::{CsvFile, CsvSink};
pub use definition::{ColumnDefinition, ColumnValue, StatisticKind, TableDefinition, ValueKind};
pub use engine::{
    SampleInput, SummaryWork, TableOptions, TableRun, Value, explain_summary, no_keywords, sample_values,
    written,
};
pub use error::TableError;
pub use format::{Cell, LARGE, NumberStyle, flowjo_number};
pub use long::{LONG_FIELDS, LongSink, measure_cells, unique_headers};
pub use sink::{MemoryTable, TableSink};
pub use xlsx::XlsxFile;
