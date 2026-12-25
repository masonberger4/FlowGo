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
//!   parameter of a sample. A scale decides which bin a value falls in, and
//!   where a value is drawn on an axis. There are six: linear, logarithmic,
//!   FlowJo's biexponential, arcsinh, Logicle and Hyperlog.
//!   [`AxisSettings`] is a scale as plain numbers, the way a FlowJo
//!   workspace stores it for each parameter of each sample.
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
//! * The geometric mean of a parameter on a biexponential scale, digit for
//!   digit ([`flowjo_stored_value`]).
//!
//! Implemented from FlowJo's file format and documentation but **not yet
//! checked against FlowJo**, because no workspace on hand contains them:
//!
//! * Rectangle, range, quadrant and ellipse gates, inverted gates, and the
//!   boolean NOT, AND and OR gates.
//! * A biexponential y axis, events beyond the ends of an axis, and
//!   resolutions other than 256.
//! * Every statistic other than the ones above. See [`Statistic`].
//! * Gates and statistics on a logarithmic, arcsinh, Logicle or Hyperlog
//!   axis. See the next section.
//!
//! # The logarithmic, arcsinh, Logicle and Hyperlog scales
//!
//! The curves themselves are the published ones (Gating-ML 2.0, and Moore
//! and Parks' Logicle code), and agree with two independent references to
//! better than one part in a million million: the C code of the FlowUtils
//! library and a 40-digit evaluation of the definitions. FlowJo's `log`,
//! `linear` and `biex` workspace elements are read and written back
//! unchanged for every element of the real workspaces on hand.
//!
//! What could not be checked, because no FlowJo workspace on hand has a gate
//! or a statistic on one of these scales, or a `fasinh`, `logicle` or
//! `hyperlog` element at all:
//!
//! * **The gate bin.** These scales round a position to a bin, as the linear
//!   scale does. FlowJo may floor it, as it does on the biexponential scale.
//!   A gate on such an axis can differ from FlowJo's count by the events
//!   within half a bin of its outline.
//! * **What FlowJo does with a `logicle` element.** It is read as the exact
//!   Logicle. One open reader of FlowJo workspaces reads it as FlowJo's
//!   biexponential table instead ([`LogicleSettings::as_flowjo_biex`]).
//! * **The attributes of FlowJo's `hyperlog` and `fasinh` elements.** They
//!   are taken from Gating-ML 2.0 and from the open readers.
//! * **Statistics FlowJo computes on the scale**, such as the geometric
//!   mean, which it takes from table channels on a biexponential axis.
//!
//! FlowJo's `miltenyi` scale is not implemented and is reported as
//! [`GateError::UnsupportedScale`].

mod auto;
mod axis;
mod codec;
mod doublets;
mod error;
mod gate;
mod grid;
mod mask;
mod peaks;
mod positive;
mod scale;
mod scatter;
mod source;
mod stats;
mod transform;
mod tree;
mod viability;
mod work;

pub use auto::{
    AutoFit, AutoGate, AutoMethod, AutoSample, AutoStep, Check, FewSamples, LiveLine, OWN_FIT_EVENTS,
    Placement, Pulse, Side, Tightness, auto_gate, auto_gate_chain, auto_gate_each, auto_gate_kinds,
    auto_members,
};
pub use axis::{AxisSettings, LinearSettings, WspTransform};
pub use doublets::DoubletLimit;
pub use error::{GateError, SourceError};
pub use gate::{Gate, Interval, ParameterId, PreparedGate, Scales, Shape};
pub use grid::in_flowjo_polygon;
pub use mask::EventMask;
pub use peaks::{BeadCheck, BeadGates, BeadPeak, auto_bead_gates};
pub use positive::{ControlCells, ControlCheck, ControlCut, control_cut, control_needs, count_from};
pub use scale::{BIEX_CHANNELS, BiexSettings, BiexTable, FLOWJO_RESOLUTION, MAX_RESOLUTION, Scale};
pub use source::{Columns, EventSource};
pub use stats::{Ranked, StatOptions, StatRequest, Statistic, flowjo_stored_value};
pub use transform::{
    ArcsinhScale, ArcsinhSettings, Hyperlog, HyperlogSettings, LogScale, LogSettings, Logicle,
    LogicleSettings,
};
pub use tree::{CHUNK_EVENTS, Evaluation, GatingTree, Population, PopulationId, Rule, Update};
pub use work::{ChannelMean, Fullest, Moments, StatWork, Work};
