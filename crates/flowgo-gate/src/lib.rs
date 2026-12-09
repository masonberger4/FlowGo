//! FlowGo's gating engine: gates, the gating tree and population
//! statistics, with FlowJo's counts.
//!
//! FlowJo does not test an event against the exact outline of a gate. It
//! snaps every event and every gate vertex to an integer grid, 256 steps per
//! axis, and tests integer points against an integer shape. This crate does
//! the same by default, so a gate drawn in FlowJo has the same count here,
//! and a workspace can move either way without its numbers changing.
//!
//! # Example
//!
//! ```
//! use flowgo_gate::{Columns, Gate, GatingTree, PopulationId, Scale, Scales, StatRequest, Statistic};
//!
//! # fn main() -> Result<(), flowgo_gate::GateError> {
//! // Two parameters of a tiny sample, held in memory.
//! let fsc = vec![52_000.0, 61_000.0, 9_000.0, 70_500.0];
//! let ssc = vec![30_000.0, 41_000.0, 2_500.0, 250_000.0];
//! let mut events = Columns::new(vec![fsc, ssc])?;
//!
//! // Counts depend on how each parameter is shown, so the scales come first.
//! let scales = Scales::new()
//!     .with(0, Scale::linear(0.0, 262_144.0)?)
//!     .with(1, Scale::linear(0.0, 262_144.0)?);
//!
//! let cells = PopulationId(1);
//! let mut tree = GatingTree::new();
//! let outline = vec![[40_000.0, 20_000.0], [80_000.0, 20_000.0], [80_000.0, 60_000.0], [40_000.0, 60_000.0]];
//! tree.add_gate(cells, "Cells", None, Gate::polygon(0, 1, outline))?;
//!
//! let evaluation = tree.evaluate(&scales, &mut events)?;
//! assert_eq!(evaluation.count(cells), Some(2));
//!
//! let requests = [
//!     StatRequest::of(cells, Statistic::FreqOfParent),
//!     StatRequest::of(cells, Statistic::Median(0)),
//! ];
//! let statistics = evaluation.statistics(&tree, &scales, &mut events, &requests)?;
//! assert_eq!(statistics, [Some(50.0), Some(56_500.0)]);
//! # Ok(())
//! # }
//! ```
//!
//! # How it is put together
//!
//! * [`Scale`] is how a parameter is shown, and [`Scales`] holds one per
//!   parameter of a sample. A scale decides which bin a value falls in.
//! * [`Gate`] is an outline on one or two parameters. [`Population`] gives it
//!   a stable id, a name and a parent, and [`GatingTree`] holds the
//!   populations of a sample. These are plain data with nothing computed in
//!   them, so they can be stored, compared, undone and redone.
//! * [`GatingTree::evaluate`] reads the sample once from an [`EventSource`]
//!   and returns an [`Evaluation`]: one bit per event per population, and
//!   the counts. [`Evaluation::statistics`] computes [`Statistic`]s from it.
//! * [`GatingTree::update`] brings an evaluation up to date after an edit.
//!   It computes again only the populations the edit can have changed, and
//!   reads only the parameters their gates are on.
//! * [`Gate::to_bytes`], [`Rule::to_bytes`], [`Population::to_bytes`] and
//!   [`Scale::to_bytes`] are the exact, versioned encoding the workspace
//!   file stores, and the matching `from_bytes` reads it back.
//!
//! # Memory
//!
//! The engine never holds a column. It reads [`CHUNK_EVENTS`] events of the
//! parameters in use at a time, and keeps one bit per event per population.
//! A million-event sample with ten populations takes about 1.3 MB of masks,
//! and each gate takes 8 KB once drawn on the grid.
//!
//! # What has been checked against FlowJo
//!
//! Checked against the counts and statistics FlowJo 10.10.1 stored in real
//! workspaces (BD FACSDiscover A8 and Bio-Rad ZE5 data), where this engine
//! reproduces every stored number:
//!
//! * Polygon gates on linear axes and on a biexponential x axis, nested
//!   three deep, at the default resolution of 256.
//! * Counts and frequencies.
//! * The geometric mean of a parameter on a biexponential scale.
//!
//! Implemented from FlowJo's file format and documentation but **not yet
//! checked against FlowJo**, because no workspace on hand contains them:
//!
//! * Rectangle, range, quadrant and ellipse gates, inverted gates, and the
//!   boolean NOT, AND and OR gates.
//! * A biexponential y axis, events beyond the ends of an axis, and
//!   resolutions other than 256.
//! * Every statistic other than the ones above. See [`Statistic`].
//!
//! Log and other scales are not implemented yet.

mod codec;
mod error;
mod gate;
mod grid;
mod mask;
mod scale;
mod source;
mod stats;
mod tree;

pub use error::{GateError, SourceError};
pub use gate::{Gate, Interval, ParameterId, PreparedGate, Scales, Shape};
pub use grid::in_flowjo_polygon;
pub use mask::EventMask;
pub use scale::{BIEX_CHANNELS, BiexSettings, BiexTable, FLOWJO_RESOLUTION, MAX_RESOLUTION, Scale};
pub use source::{Columns, EventSource};
pub use stats::{StatOptions, StatRequest, Statistic};
pub use tree::{CHUNK_EVENTS, Evaluation, GatingTree, Population, PopulationId, Rule, Update};
