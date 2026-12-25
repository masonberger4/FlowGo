//! Automatic gate placement: gates drawn from the events themselves.
//!
//! An automatic gate is fitted on the same 256-step grid a FlowJo plot is
//! drawn on, from the events of one population in one sample or pooled from
//! many. What comes out is an ordinary polygon [`Gate`] in data units, with
//! its vertices in the middle of grid cells. It can be stored, edited, moved
//! to another sample or sent to FlowJo like a gate drawn by hand, and the
//! engine counts it the same way.
//!
//! Two placements cover the usual first gates of a plate:
//!
//! * [`AutoMethod::Cluster`] outlines one cluster: the largest one on the
//!   plot, or the one under a point the user clicked. It is how cells are
//!   taken apart from debris, and single cells from doublets.
//! * [`AutoMethod::Split`] cuts the plot in two along a line and keeps one
//!   side: the dim side of a viability dye for live cells. The line sits in
//!   the valley between two clusters, and where there is only one cluster it
//!   sits a few widths of that cluster away from its peak.
//!   [`AutoMethod::Live`] does this for a viability dye against scatter.
//!
//! [`auto_gate`] places one gate. [`auto_gate_chain`] places a nested series,
//! each inside the one before. Both take any number of samples: one sample
//! gives a gate fitted to that sample, and the samples of a group give one
//! gate for the whole group, fitted to their pooled events.
//!
//! # Example
//!
//! ```
//! use flowgo_gate::{auto_gate_chain, AutoSample, AutoStep, Columns, Scale, Scales};
//!
//! # fn main() -> Result<(), flowgo_gate::GateError> {
//! // A tight cluster of cells and a little debris near the origin.
//! let (mut fsc, mut ssc) = (Vec::new(), Vec::new());
//! for i in 0..2_000_u32 {
//!     let (a, b) = (f64::from(i % 40), f64::from(i / 40 % 50));
//!     fsc.push(90_000.0 + 600.0 * a);
//!     ssc.push(70_000.0 + 500.0 * b);
//! }
//! for i in 0..200_u32 {
//!     fsc.push(6_000.0 + 40.0 * f64::from(i % 20));
//!     ssc.push(4_000.0 + 30.0 * f64::from(i / 20));
//! }
//! let mut events = Columns::new(vec![fsc, ssc])?;
//! let scales = Scales::new()
//!     .with(0, Scale::linear(0.0, 262_144.0)?)
//!     .with(1, Scale::linear(0.0, 262_144.0)?);
//!
//! let steps = [AutoStep::cells(0, 1)];
//! let mut samples = [AutoSample { scales: &scales, source: &mut events, parent: None }];
//! let gates = auto_gate_chain(&steps, &mut samples)?;
//! assert_eq!(gates[0].name, "Cells");
//! assert_eq!(gates[0].fit.inside_events, 2_000);
//! # Ok(())
//! # }
//! ```
//!
//! # What has been checked
//!
//! The defaults were tuned on, and the placements compared with, the gates
//! drawn by hand in three FlowJo workspaces (two cytometers, 384 samples):
//! see `tests/private_autogate.rs`. A hand-drawn gate is a judgement, so an
//! automatic one agrees with it closely, not exactly.

use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

use crate::doublets::DoubletLimit;
use crate::error::GateError;
use crate::gate::{Gate, ParameterId, Scales};
use crate::mask::EventMask;
use crate::scale::{Binner, FLOWJO_RESOLUTION, NO_BIN, Scale};
use crate::scatter::{LogGrid, Plate, Summary, Survey};
use crate::source::EventSource;
use crate::tree::CHUNK_EVENTS;
use crate::viability::{Common, Histogram, LiveCut, Ratios, middle_width};

/// The usual least number of events a sample's population needs for a gate
/// of its own in [`auto_gate_each`].
pub const OWN_FIT_EVENTS: u64 = 500;

/// Grid steps per axis. Gates are fitted on FlowJo's plot grid.
pub(crate) const N: usize = FLOWJO_RESOLUTION as usize;
/// A cell with no basin.
pub(crate) const NONE: u32 = u32::MAX;
/// Fewer events than this on the plot and no gate is placed.
const MIN_EVENTS: f64 = 20.0;
/// Smoothing, in grid steps, that finds the cluster with the most events
/// rather than the sharpest peak.
const COARSE_SIGMA: f64 = 8.0;
/// A peak is a cluster of its own when it stands this far above the saddle
/// that joins it to a higher one, as a share of its own height.
const PROMINENCE: f64 = 0.25;
/// Density below this share of the highest peak belongs to no cluster.
const FLOOR: f64 = 0.01;
/// A cluster counts when it holds at least this share of the events.
const SIGNIFICANT: f64 = 0.03;
/// The most vertices an outline is given.
const MAX_VERTICES: usize = 12;
/// A vertex that changes the outline by less than this, in doubled grid
/// cells, is dropped.
const MIN_CORNER: i64 = 6;
/// The tightest outline the click-to-gate tool draws, as a share of the peak.
const MAX_LEVEL: f64 = 0.9;
/// Steps either side of the pooled peak in which a sample's own peak is
/// looked for, across a split.
const PEAK_REACH: usize = 12;
/// Grid steps a split gate reaches past the outermost events.
const PAD: usize = 4;

/// With fewer samples than this, none is held against the others.
const FEW_SAMPLES: usize = 6;
/// An outline that keeps this much less of its sample than the outline of
/// the middle sample does is worth a look, as a share of the sample. More,
/// when the samples differ much among themselves.
const KEEPS_LESS: f64 = 0.25;
/// The fewest cells on either side of a live gate whose sizes are compared.
const SIZE_EVENTS: usize = 50;
/// Dyed cells look dead when their forward per side scatter is at most this
/// share of that of the undyed ones. Halves of one live cluster, parted by a
/// dye, differ this much in about 1 sample in 50.
const DEAD_SHAPE: f64 = 0.8;
/// Undyed cells may be debris when their forward scatter is at most this
/// share of that of the dyed ones.
const SMALL: f64 = 0.5;
/// Grid steps either side of the line of a split that count as its edge.
const EDGE: usize = 4;
/// The share of the events on the edge of a split that makes it worth a look.
const EDGE_SHARE: f64 = 0.1;

/// The side of a split that is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The low side of the x parameter: cells a dye did not stain.
    Low,
    /// The high side of the x parameter: cells a dye stained.
    High,
}

/// How closely an outline follows the middle of its cluster.
///
/// The usual outlines share the most events with gates drawn by hand. On the
/// plates they were measured on, a loose outline of the cells keeps 7 to 10
/// in 100 more of the events than the usual one, and a tight one 8 to 12 in
/// 100 fewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tightness {
    /// Far down the sides of the cluster: more of the sparse events around it.
    Loose,
    /// Where hand-drawn gates usually sit.
    #[default]
    Usual,
    /// High up the sides of the cluster: only its dense middle.
    Tight,
}

/// What a scatter area is shown against to tell doublets from single cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pulse {
    /// The width of the pulse. A doublet's is larger.
    Width,
    /// The height of the pulse. A doublet's is small for its area.
    Height,
}

/// How an automatic gate is placed on a plot of two parameters.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum AutoMethod {
    /// Outlines one cluster of events.
    Cluster {
        /// How far down the cluster's sides the outline sits: the density on
        /// the outline as a share of the density at the cluster's peak,
        /// above 0 and below 1. A smaller level makes a wider gate.
        level: f64,
        /// A point inside the cluster to outline, in data units, such as
        /// the point a user clicked. `None` outlines the cluster with the
        /// most events.
        seed: Option<[f64; 2]>,
    },
    /// Outlines the cells on two scatter areas. Which cluster is the cells
    /// and which is debris is settled on logarithmic axes, whatever the axes
    /// of the plot are, and the outline is drawn from the events that are
    /// not debris.
    Cells {
        /// How far down the cluster's sides the outline sits, as for
        /// [`AutoMethod::Cluster`].
        level: f64,
    },
    /// Outlines the single cells on a scatter area (x) against the width or
    /// the height of the same pulse (y): the cluster with the most events,
    /// without the events at its far end that are both so large and so long
    /// that they are two cells.
    SingleCells {
        /// How far down the cluster's sides the outline sits, as for
        /// [`AutoMethod::Cluster`].
        level: f64,
        /// What the y axis shows. `None` outlines the whole cluster.
        pulse: Option<Pulse>,
    },
    /// Outlines the cluster under a point, with the outline passing through
    /// that point: FlowJo's Autogate tool. As the pointer moves away from
    /// the middle of a cluster the candidate gate widens, and a click keeps
    /// it.
    Contour {
        /// The point the outline passes through, in data units.
        through: [f64; 2],
    },
    /// Cuts the plot along a line and keeps the events on one side of it.
    ///
    /// The line follows the tilt of the kept cluster, so it need not be
    /// vertical. Between two clusters it runs along the bottom of the
    /// valley. With one cluster it runs `spread` widths from the cluster's
    /// peak, the width being measured on the cluster's outer side, away
    /// from the cut.
    Split {
        /// The side of the x parameter to keep.
        keep: Side,
        /// How far from the peak the cut sits when there is one cluster, in
        /// standard deviations of the cluster. Above 0.
        spread: f64,
    },
    /// Keeps the live cells on a viability dye (x) against a scatter area
    /// (y): the events with little dye for their size.
    ///
    /// The line is one amount of dye per unit of scatter, so on the plot it
    /// leans and may curve. It lies in the gap between live and dead cells.
    /// A sample without a gap of its own takes the one the other samples
    /// have, and when none has any the line sits beside the only cluster.
    /// Against a y axis that is not linear or logarithmic, which is no
    /// scatter, the line is one amount of dye.
    Live,
}

impl AutoMethod {
    /// The default outline level for cells against debris.
    pub const CELLS_LEVEL: f64 = 0.07;
    /// The default outline level for single cells against doublets.
    pub const SINGLETS_LEVEL: f64 = 0.03;
    /// The default distance of a split from a lone cluster's peak.
    pub const SPREAD: f64 = 3.0;

    /// Cells against debris, this tight.
    pub fn cells(tightness: Tightness) -> AutoMethod {
        AutoMethod::Cells {
            level: match tightness {
                Tightness::Loose => 0.02,
                Tightness::Usual => AutoMethod::CELLS_LEVEL,
                Tightness::Tight => 0.15,
            },
        }
    }

    /// Single cells against doublets, this tight, on a plot whose y axis
    /// shows `pulse`.
    pub fn single_cells(tightness: Tightness, pulse: Option<Pulse>) -> AutoMethod {
        AutoMethod::SingleCells {
            level: match tightness {
                Tightness::Loose => 0.01,
                Tightness::Usual => AutoMethod::SINGLETS_LEVEL,
                Tightness::Tight => 0.08,
            },
            pulse,
        }
    }

    /// An outline of the largest cluster at this level.
    pub fn cluster(level: f64) -> AutoMethod {
        AutoMethod::Cluster { level, seed: None }
    }

    /// An outline of the cluster around a point, in data units, at this
    /// level. This is the click-to-gate tool.
    pub fn cluster_at(seed: [f64; 2], level: f64) -> AutoMethod {
        AutoMethod::Cluster {
            level,
            seed: Some(seed),
        }
    }

    /// An outline around the cluster under a point, passing through the
    /// point, in data units. This is the hover of the click-to-gate tool.
    pub fn contour_through(point: [f64; 2]) -> AutoMethod {
        AutoMethod::Contour { through: point }
    }

    /// A split that keeps one side, with the default spread.
    pub fn split(keep: Side) -> AutoMethod {
        AutoMethod::Split {
            keep,
            spread: AutoMethod::SPREAD,
        }
    }

    /// The density on the outline as a share of the density at the cluster's
    /// peak, for a method that is given one.
    pub fn level(&self) -> Option<f64> {
        match self {
            AutoMethod::Cells { level }
            | AutoMethod::Cluster { level, .. }
            | AutoMethod::SingleCells { level, .. } => Some(*level),
            _ => None,
        }
    }

    fn validate(&self) -> Result<(), GateError> {
        match self {
            AutoMethod::Cells { level } | AutoMethod::SingleCells { level, .. } => valid_level(*level)?,
            AutoMethod::Cluster { level, seed } => {
                valid_level(*level)?;
                if seed.is_some_and(|s| !(s[0].is_finite() && s[1].is_finite())) {
                    return Err(no_gate("the point to gate around is not a number"));
                }
            }
            AutoMethod::Contour { through } => {
                if !(through[0].is_finite() && through[1].is_finite()) {
                    return Err(no_gate("the point to gate around is not a number"));
                }
            }
            AutoMethod::Live => {}
            AutoMethod::Split { spread, .. } => {
                if !(*spread > 0.0 && spread.is_finite()) {
                    return Err(no_gate(format!("the spread must be above 0, not {spread}")));
                }
            }
        }
        Ok(())
    }
}

fn valid_level(level: f64) -> Result<(), GateError> {
    if level > 0.0 && level < 1.0 {
        Ok(())
    } else {
        Err(no_gate(format!(
            "the outline level must be between 0 and 1, not {level}"
        )))
    }
}

/// One automatic gate to place: its name, its two parameters and how.
#[derive(Debug, Clone, PartialEq)]
pub struct AutoStep {
    /// The name the population is given.
    pub name: String,
    /// The parameter on the x axis.
    pub x: ParameterId,
    /// The parameter on the y axis.
    pub y: ParameterId,
    /// How the gate is placed.
    pub method: AutoMethod,
    /// The forward and the side scatter area. With them a live gate that
    /// leaves out most cells can say whether those look dead.
    pub size: Option<(ParameterId, ParameterId)>,
    /// For a live gate, the most dye per unit of scatter a live cell has in
    /// other samples than those gated ([`LiveLine::usual`] of a gate fitted to
    /// them). It is used when the samples gated show no gap of their own.
    pub gap: Option<f64>,
}

impl AutoStep {
    /// A gate with a name of your own.
    pub fn new(name: &str, x: ParameterId, y: ParameterId, method: AutoMethod) -> AutoStep {
        AutoStep {
            name: name.to_owned(),
            x,
            y,
            method,
            size: None,
            gap: None,
        }
    }

    /// The same gate, told which parameters are the forward and the side
    /// scatter area.
    pub fn with_size(mut self, forward: ParameterId, side: ParameterId) -> AutoStep {
        self.size = Some((forward, side));
        self
    }

    /// "Cells": the main cluster on forward scatter area against side
    /// scatter area, without the debris and without the sparse far tail.
    pub fn cells(fsc_a: ParameterId, ssc_a: ParameterId) -> AutoStep {
        AutoStep::new("Cells", fsc_a, ssc_a, AutoMethod::cells(Tightness::Usual))
    }

    /// "Single Cells": the main band on scatter area against the width or
    /// the height of the same scatter, without the doublets beside it.
    pub fn single_cells(scatter_a: ParameterId, scatter_w_or_h: ParameterId, pulse: Pulse) -> AutoStep {
        AutoStep::new(
            "Single Cells",
            scatter_a,
            scatter_w_or_h,
            AutoMethod::single_cells(Tightness::Usual, Some(pulse)),
        )
    }

    /// "Live": the events with little of a viability dye on the x axis,
    /// against a scatter area.
    pub fn live(viability: ParameterId, scatter: ParameterId) -> AutoStep {
        AutoStep::new("Live", viability, scatter, AutoMethod::Live)
    }
}

/// One sample an automatic gate is fitted to.
#[derive(Debug)]
pub struct AutoSample<'a, S: ?Sized> {
    /// The sample's axis scales. The scales of the first sample set the grid
    /// the gate is fitted on.
    pub scales: &'a Scales,
    /// The sample's events.
    pub source: &'a mut S,
    /// The population to gate inside, from an [`Evaluation`](crate::Evaluation)
    /// of this sample, or `None` for all events.
    pub parent: Option<&'a EventMask>,
}

/// How an automatic gate came to sit where it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Placement {
    /// The outline of a cluster.
    Outline,
    /// A split along the valley between two clusters.
    Valley,
    /// A split beside a lone cluster, set by the cluster's own width. Worth
    /// a look: with nothing on the far side there was no valley to find.
    Spread,
    /// A split of a sample with one cluster, placed by the valley the other
    /// samples have.
    Shared,
}

/// Why an automatic gate is worth a look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Check {
    /// The sample's events lie mostly where the other samples have debris.
    OnDebris,
    /// The sample's cells lie far from those of every other sample.
    Elsewhere,
    /// The gate keeps far less of the sample than the gate of the middle
    /// sample keeps of that one: this many percent.
    KeepsLess {
        /// What the middle sample's gate keeps, in percent of its parent.
        usual_percent: u8,
    },
    /// The line of a split runs through events and not through a gap, so
    /// moving it a little changes what it keeps.
    Edge {
        /// The share of the events that lie at the line, in percent.
        percent: u8,
    },
    /// The sample's cells form one cluster close to where the other samples
    /// part live from dead, so it may be either.
    Between,
    /// Too few samples show live and dead cells apart, if any do, and the one
    /// group there is lies away from zero. That is as true of cells that all took up the dye
    /// as of live cells that glow by themselves, so the dye cannot tell which
    /// they are. The gate keeps them.
    OneGroup,
    /// The sample has events enough for a gate of its own, but no cluster
    /// where the other samples have theirs, nor one that holds most of its
    /// events. It has the gate of the samples together.
    NoneOfItsOwn,
    /// The line of a live gate lies far from those of the other samples.
    Unlike,
    /// A live gate keeps less than half of the cells. The others took up the
    /// dye: most are dead, or live cells take it up as well.
    MostlyDyed,
    /// Like [`Check::MostlyDyed`], and the cells left out have less forward
    /// scatter for their side scatter than the cells kept, as dead cells do.
    DyedLookDead {
        /// The forward per side scatter of the cells left out, in percent of
        /// that of the cells kept.
        percent: u8,
    },
    /// Like [`Check::MostlyDyed`], and the cells kept are so much smaller
    /// than the cells left out that they may be debris.
    KeepsSmall {
        /// The forward scatter of the cells kept, in percent of that of the
        /// cells left out.
        percent: u8,
    },
}

/// The line of a live gate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LiveLine {
    /// The most dye a live cell has, per unit of scatter. The gate follows it
    /// to the nearest step of the plot's grid.
    pub ratio: f64,
    /// Where the gap between live and dead cells usually lies in the samples
    /// fitted together, when they show one.
    pub usual: Option<f64>,
    /// Whether that is the gap of the samples of the same kind of cells, and
    /// not of all the samples. See [`auto_gate_kinds`].
    pub of_kind: bool,
    /// The samples that gap is of, when too few of those gated together show
    /// one for it to be the gap of them all, and there was no other.
    pub few: Option<FewSamples>,
    /// False when the y axis is no scatter: `ratio` is then an amount of dye.
    pub per_scatter: bool,
}

/// The few samples whose gap between live and dead cells placed the live
/// gates of all the samples gated together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FewSamples {
    /// How many they are.
    pub samples: usize,
    /// The kind of cells they hold, when it is one kind that shows the gap.
    /// See [`auto_gate_kinds`].
    pub kind: Option<usize>,
}

/// What an automatic gate was fitted to and what it selects.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AutoFit {
    /// Events of the parent population, in the samples the gate is for.
    pub parent_events: u64,
    /// Events the gate selects, in the samples the gate is for.
    pub inside_events: u64,
    /// Whether the gate was fitted to the pooled events of several samples.
    /// From [`auto_gate_each`] it marks a sample that had too few events
    /// for a gate of its own and was given the gate of all the samples.
    pub pooled: bool,
    /// Whether the gate it was given is that of the samples of the same kind
    /// of cells, and not of all the samples. See [`auto_gate_kinds`].
    pub of_kind: bool,
    /// Whether a gate of single cells was fitted around the sample's own
    /// main cluster because that lies away from the single cells of all the
    /// samples together, as small cells do on a plate of larger ones.
    pub apart: bool,
    /// Clusters found on the plot that hold a real share of the events.
    pub clusters: usize,
    /// How the gate was placed.
    pub placement: Placement,
    /// The line, for a live gate.
    pub line: Option<LiveLine>,
    /// What was taken for a doublet, for a gate of single cells.
    pub doublets: Option<DoubletLimit>,
    /// Why the gate is worth a look, when it is.
    pub check: Option<Check>,
}

/// An automatic gate, ready to add to a gating tree.
#[derive(Debug, Clone, PartialEq)]
pub struct AutoGate {
    /// The name from the step.
    pub name: String,
    /// The gate: a polygon in data units.
    pub gate: Gate,
    /// What it was fitted to and what it selects.
    pub fit: AutoFit,
}

/// Places one automatic gate from the events of the samples' parent
/// populations, pooled.
///
/// Pass one sample for a gate of its own, or the samples of a group for one
/// gate they share. Fails with [`GateError::AutoGate`] when the plot holds
/// too few events to place a gate from.
pub fn auto_gate<S: EventSource + ?Sized>(
    step: &AutoStep,
    samples: &mut [AutoSample<'_, S>],
) -> Result<AutoGate, GateError> {
    let parents: Vec<Option<&EventMask>> = samples.iter().map(|s| s.parent).collect();
    place(step, samples, &parents).map(|(gate, _)| gate)
}

/// Places a nested series of automatic gates: the first inside the samples'
/// parent populations, each later one inside the gate before it.
///
/// The gates come back in the order of the steps. Add them to a tree with
/// each one the parent of the next.
pub fn auto_gate_chain<S: EventSource + ?Sized>(
    steps: &[AutoStep],
    samples: &mut [AutoSample<'_, S>],
) -> Result<Vec<AutoGate>, GateError> {
    let mut members: Vec<Option<EventMask>> = samples.iter().map(|s| s.parent.cloned()).collect();
    let mut gates = Vec::with_capacity(steps.len());
    for step in steps {
        let parents: Vec<Option<&EventMask>> = members.iter().map(Option::as_ref).collect();
        let (gate, inside) = place(step, samples, &parents)?;
        members = inside.into_iter().map(Some).collect();
        gates.push(gate);
    }
    Ok(gates)
}

/// Places the nested series once for every sample, each sample's gates
/// fitted to its own events: a plate gated well by well.
///
/// Every gate is first fitted to all the samples together, which settles
/// what is on the plot: which cluster is the cells, where the valley
/// between live and dead lies. Each sample's gate is then fitted to that
/// sample's events around the same cluster or in the same valley, so a gate
/// follows its sample without ever landing on a different population.
///
/// Cells and debris ([`AutoMethod::Cells`]) are told apart in each sample by
/// itself, since cells of different kinds scatter light differently. The
/// other samples settle what one alone leaves open: which of two like
/// clusters is the cells, whether a lone cluster is only debris, and where
/// debris ends that has grown together with the cells.
///
/// A gate that does not fit the rest of the samples says so in
/// [`AutoFit::check`].
///
/// A sample keeps the gate of all the samples together, inside its own
/// parent population, when that population holds fewer than `min_events`
/// events, too few to place a gate from, or no cluster where the others
/// have theirs. Its fit says so in [`AutoFit::pooled`]. [`OWN_FIT_EVENTS`]
/// is the usual `min_events`.
///
/// The result has one series per sample, in the order of the samples. The
/// counts in each fit are that sample's own.
pub fn auto_gate_each<S: EventSource + ?Sized>(
    steps: &[AutoStep],
    samples: &mut [AutoSample<'_, S>],
    min_events: u64,
) -> Result<Vec<Vec<AutoGate>>, GateError> {
    auto_gate_kinds(steps, samples, &[], min_events)
}

/// [`auto_gate_each`] for samples that hold different kinds of cells, such
/// as cell lines. `kinds` has a number for the kind of each sample, or `None`
/// where it is not known, in the order of the samples. Missing ones are not
/// known.
///
/// Kinds of cells take up different amounts of a viability dye, so a
/// [`AutoMethod::Live`] gate is fitted within each kind that shows a gap
/// between live and dead cells in at least three samples: a sample borrows
/// from its own kind, not from the whole plate. A kind without a gap of its
/// own is gated as [`auto_gate_each`] does, and so is one whose gap would
/// turn a large group of cells live that the plate's gap leaves out: the dye
/// alone cannot say what that group is. [`LiveLine::of_kind`] tells the two
/// apart. Where the samples together show no gap, that of a single kind places
/// the line of the others too ([`LiveLine::few`]).
///
/// Kinds of cells also differ in size, so a sample with too few events for a
/// [`AutoMethod::SingleCells`] gate of its own is given that of its kind, when
/// the kind has `min_events` in all ([`AutoFit::of_kind`]). The other gates do
/// not use the kinds.
pub fn auto_gate_kinds<S: EventSource + ?Sized>(
    steps: &[AutoStep],
    samples: &mut [AutoSample<'_, S>],
    kinds: &[Option<usize>],
    min_events: u64,
) -> Result<Vec<Vec<AutoGate>>, GateError> {
    let kind_of = |at: usize| kinds.get(at).copied().flatten();
    let mut members: Vec<Option<EventMask>> = samples.iter().map(|s| s.parent.cloned()).collect();
    let mut series: Vec<Vec<AutoGate>> = samples.iter().map(|_| Vec::with_capacity(steps.len())).collect();
    for step in steps {
        let parents: Vec<Option<&EventMask>> = members.iter().map(Option::as_ref).collect();
        let plot = Plot::of(step, samples)?;
        let together = plot.fit_pooled(samples, &parents, kinds)?;
        let plate = plot.plate(samples, &parents, min_events)?;
        let mut of_kinds: BTreeMap<usize, Fitted> = BTreeMap::new();
        let mut beside: BTreeMap<usize, Fitted> = BTreeMap::new();
        if let Anchor::Live(common) = &together.anchor {
            let named: BTreeSet<usize> = (0..samples.len()).filter_map(kind_of).collect();
            for kind in named {
                let members: Vec<usize> = (0..samples.len())
                    .filter(|&at| kind_of(at) == Some(kind))
                    .collect();
                let fitted = plot.fit_live_kind(samples, &parents, &members, common)?;
                if fitted.is_none() && common.few().is_some() {
                    let common = plot.beside_gap_of_few(samples, &parents, &members, *common)?;
                    let anchor = Anchor::Live(common);
                    beside.insert(
                        kind,
                        Fitted {
                            anchor,
                            ..together.clone()
                        },
                    );
                }
                of_kinds.extend(fitted.map(|fitted| (kind, fitted)));
            }
        }
        // What a sample without a gate of its own borrows from its kind.
        let mut lent: BTreeMap<usize, Option<Fitted>> = BTreeMap::new();
        let mut inside = Vec::with_capacity(samples.len());
        for at in 0..samples.len() {
            let parent_events = parents[at].map_or(samples[at].source.event_count(), EventMask::count);
            let own_kind = kind_of(at).and_then(|kind| of_kinds.get(&kind));
            let beside = kind_of(at).and_then(|kind| beside.get(&kind));
            let together = own_kind.or(beside).unwrap_or(&together);
            let own = if parent_events >= min_events {
                match plot.fit_own(&mut samples[at..=at], &parents[at..=at], together, plate.as_ref()) {
                    Ok(own) => Some(own),
                    Err(GateError::AutoGate(_)) => None,
                    Err(other) => return Err(other),
                }
            } else {
                None
            };
            let pooled = own.is_none();
            let borrowed = match (&step.method, kind_of(at)) {
                (AutoMethod::SingleCells { level, pulse }, Some(kind)) if pooled => {
                    if let Entry::Vacant(entry) = lent.entry(kind) {
                        let members: Vec<usize> = (0..samples.len())
                            .filter(|&at| kind_of(at) == Some(kind))
                            .collect();
                        let (rule, around) = ((*level, *pulse), &together.anchor);
                        entry.insert(
                            plot.fit_singles_kind(samples, &parents, &members, rule, around, min_events)?,
                        );
                    }
                    lent.get(&kind).and_then(Option::as_ref)
                }
                _ => None,
            };
            let fitted = own.as_ref().or(borrowed).unwrap_or(together);
            let gate = plot.gate(fitted);
            let selected = members_of(&gate, &mut samples[at], parents[at])?;
            // What marks all the samples together says nothing of this one.
            let mut check = own.as_ref().and_then(|own| own.check);
            if pooled && parent_events >= min_events && fitted.placement == Placement::Outline {
                check = Some(Check::NoneOfItsOwn);
            }
            if let (Some(Check::MostlyDyed), Some(size)) = (check, step.size) {
                check = check_size(size, &mut samples[at], parents[at], &selected)?.or(check);
            }
            series[at].push(AutoGate {
                name: step.name.clone(),
                gate,
                fit: AutoFit {
                    parent_events,
                    inside_events: selected.count(),
                    pooled,
                    of_kind: pooled && (own_kind.is_some() || borrowed.is_some()),
                    apart: own.as_ref().is_some_and(|own| own.apart),
                    clusters: fitted.clusters,
                    placement: fitted.placement,
                    line: fitted.line.map(|line| LiveLine {
                        of_kind: own_kind.is_some(),
                        ..line
                    }),
                    doublets: fitted.doublets,
                    check,
                },
            });
            inside.push(Some(selected));
        }
        if together.placement == Placement::Outline {
            check_shares(&mut series, min_events);
        }
        members = inside;
    }
    Ok(series)
}

/// Marks the samples whose newest gate keeps far less than the others' do.
fn check_shares(series: &mut [Vec<AutoGate>], min_events: u64) {
    let share = |fit: &AutoFit| fit.inside_events as f64 / fit.parent_events.max(1) as f64;
    let mut shares: Vec<f64> = series
        .iter()
        .filter_map(|gates| gates.last())
        .filter(|gate| gate.fit.parent_events >= min_events)
        .map(|gate| share(&gate.fit))
        .collect();
    if shares.len() < FEW_SAMPLES {
        return;
    }
    let middle = |values: &mut Vec<f64>| {
        values.sort_unstable_by(f64::total_cmp);
        values[values.len() / 2]
    };
    let usual = middle(&mut shares);
    let mut off: Vec<f64> = shares.iter().map(|s| (s - usual).abs()).collect();
    // Three standard deviations, when most samples follow a normal curve.
    let least = usual - KEEPS_LESS.max(3.0 * 1.4826 * middle(&mut off));
    for gate in series.iter_mut().filter_map(|gates| gates.last_mut()) {
        let fit = &mut gate.fit;
        if fit.check.is_none() && fit.parent_events as f64 >= MIN_EVENTS && share(fit) < least {
            fit.check = Some(Check::KeepsLess {
                usual_percent: (100.0 * usual).round() as u8,
            });
        }
    }
}

/// What the sizes of the cells kept by a live gate and of those it leaves out
/// say about the ones left out. Nothing when the sizes are alike: a dead cell
/// need not look smaller.
fn check_size<S: EventSource + ?Sized>(
    (forward, side): (ParameterId, ParameterId),
    sample: &mut AutoSample<'_, S>,
    parent: Option<&EventMask>,
    kept: &EventMask,
) -> Result<Option<Check>, GateError> {
    // Forward scatter, and forward per side scatter, of those kept and left out.
    let mut sizes = [Vec::new(), Vec::new()];
    let mut shapes = [Vec::new(), Vec::new()];
    for_each_event(
        &mut *sample.source,
        forward,
        side,
        parent,
        |event, forward, side| {
            if forward > 0.0 && side > 0.0 && forward.is_finite() && side.is_finite() {
                let out = usize::from(!kept.contains(event));
                sizes[out].push(forward);
                shapes[out].push(forward / side);
            }
        },
    )?;
    if sizes.iter().any(|group| group.len() < SIZE_EVENTS) {
        return Ok(None);
    }
    let middle = |values: &mut Vec<f64>| {
        let half = values.len() / 2;
        *values.select_nth_unstable_by(half, f64::total_cmp).1
    };
    let [kept_size, out_size] = sizes.each_mut().map(middle);
    let [kept_shape, out_shape] = shapes.each_mut().map(middle);
    let percent = |share: f64| (100.0 * share).round() as u8;
    Ok(if kept_size <= SMALL * out_size {
        Some(Check::KeepsSmall {
            percent: percent(kept_size / out_size),
        })
    } else if out_shape <= DEAD_SHAPE * kept_shape {
        Some(Check::DyedLookDead {
            percent: percent(out_shape / kept_shape),
        })
    } else {
        None
    })
}

fn no_cluster() -> GateError {
    no_gate("no cluster of events was found on the plot")
}

fn no_gate(why: impl Into<String>) -> GateError {
    GateError::AutoGate(why.into())
}

/// Fits the gate of one step to the pooled samples and returns it with each
/// sample's members.
pub(crate) fn place<S: EventSource + ?Sized>(
    step: &AutoStep,
    samples: &mut [AutoSample<'_, S>],
    parents: &[Option<&EventMask>],
) -> Result<(AutoGate, Vec<EventMask>), GateError> {
    let plot = Plot::of(step, samples)?;
    let fitted = plot.fit_pooled(samples, parents, &[])?;
    let gate = plot.gate(&fitted);
    let mut inside = Vec::with_capacity(samples.len());
    let (mut parent_events, mut inside_events) = (0, 0);
    for (sample, parent) in samples.iter_mut().zip(parents) {
        parent_events += parent.map_or(sample.source.event_count(), EventMask::count);
        let selected = members_of(&gate, sample, *parent)?;
        inside_events += selected.count();
        inside.push(selected);
    }
    let fit = AutoFit {
        parent_events,
        inside_events,
        pooled: samples.len() > 1,
        of_kind: false,
        apart: false,
        clusters: fitted.clusters,
        placement: fitted.placement,
        line: fitted.line,
        doublets: fitted.doublets,
        check: fitted.check,
    };
    Ok((
        AutoGate {
            name: step.name.clone(),
            gate,
            fit,
        },
        inside,
    ))
}

/// The plot a step's gate is fitted on: its two parameters on the grid of
/// the first sample's scales.
struct Plot<'a> {
    step: &'a AutoStep,
    bin_x: Binner,
    bin_y: Binner,
    /// Whether the y axis is one a scatter is shown on.
    scatter: bool,
}

impl<'a> Plot<'a> {
    fn of<S: EventSource + ?Sized>(
        step: &'a AutoStep,
        samples: &[AutoSample<'_, S>],
    ) -> Result<Plot<'a>, GateError> {
        step.method.validate()?;
        let first = samples.first().ok_or_else(|| no_gate("there are no samples"))?;
        Ok(Plot {
            step,
            scatter: matches!(
                first.scales.get(step.y),
                Some(Scale::Linear { .. } | Scale::Log(_))
            ),
            bin_x: first.scales.binner(step.x, FLOWJO_RESOLUTION)?,
            bin_y: first.scales.binner(step.y, FLOWJO_RESOLUTION)?,
        })
    }

    /// The events of the samples' parent populations, counted per grid cell.
    fn counts<S: EventSource + ?Sized>(
        &self,
        samples: &mut [AutoSample<'_, S>],
        parents: &[Option<&EventMask>],
    ) -> Result<Vec<f64>, GateError> {
        let mut counts = vec![0.0; N * N];
        for (sample, parent) in samples.iter_mut().zip(parents) {
            for_each_event(
                &mut *sample.source,
                self.step.x,
                self.step.y,
                *parent,
                |_, x, y| {
                    let (cx, cy) = (self.bin_x.event_bin(x), self.bin_y.event_bin(y));
                    if cx != NO_BIN && cy != NO_BIN {
                        counts[usize::from(cy) * N + usize::from(cx)] += 1.0;
                    }
                },
            )?;
        }
        Ok(counts)
    }

    /// The logarithmic grid of the plot, when the step tells cells from debris on one.
    fn log_grid(&self) -> Option<LogGrid> {
        matches!(self.step.method, AutoMethod::Cells { .. })
            .then(|| LogGrid::new([self.bin_x.bin_value(N - 1), self.bin_y.bin_value(N - 1)]))
            .flatten()
    }

    /// The clusters of the samples' events on the logarithmic grid.
    fn survey<S: EventSource + ?Sized>(
        &self,
        grid: &LogGrid,
        samples: &mut [AutoSample<'_, S>],
        parents: &[Option<&EventMask>],
    ) -> Result<Survey, GateError> {
        let mut counts = vec![0.0; N * N];
        for (sample, parent) in samples.iter_mut().zip(parents) {
            for_each_event(
                &mut *sample.source,
                self.step.x,
                self.step.y,
                *parent,
                |_, x, y| {
                    counts[grid.cell(x, y)] += 1.0;
                },
            )?;
        }
        Survey::of(&counts)
    }

    /// What the samples large enough for a gate of their own have in common,
    /// when the step tells cells from debris.
    fn plate<S: EventSource + ?Sized>(
        &self,
        samples: &mut [AutoSample<'_, S>],
        parents: &[Option<&EventMask>],
        min_events: u64,
    ) -> Result<Option<Plate>, GateError> {
        let Some(grid) = self.log_grid() else {
            return Ok(None);
        };
        let mut found = Vec::with_capacity(samples.len());
        for at in 0..samples.len() {
            if parents[at].map_or(samples[at].source.event_count(), EventMask::count) < min_events {
                continue;
            }
            match self.survey(&grid, &mut samples[at..=at], &parents[at..=at]) {
                Ok(survey) => found.extend(Summary::of(&survey)),
                Err(GateError::AutoGate(_)) => {}
                Err(other) => return Err(other),
            }
        }
        Ok(Plate::of(&found))
    }

    /// Fits the step's gate to all the samples together.
    fn fit_pooled<S: EventSource + ?Sized>(
        &self,
        samples: &mut [AutoSample<'_, S>],
        parents: &[Option<&EventMask>],
        kinds: &[Option<usize>],
    ) -> Result<Fitted, GateError> {
        match self.step.method {
            AutoMethod::Cells { level } => self.fit_cells(samples, parents, level, None),
            AutoMethod::SingleCells { level, pulse } => {
                self.fit_singles(samples, parents, (level, pulse), None)
            }
            AutoMethod::Live => self.fit_live(samples, parents, kinds),
            _ => self.fit(&self.counts(samples, parents)?, None),
        }
    }

    /// Fits the step's gate to one sample, around what the samples show together.
    fn fit_own<S: EventSource + ?Sized>(
        &self,
        sample: &mut [AutoSample<'_, S>],
        parent: &[Option<&EventMask>],
        together: &Fitted,
        plate: Option<&Plate>,
    ) -> Result<Fitted, GateError> {
        match self.step.method {
            AutoMethod::Cells { level } => self.fit_cells(sample, parent, level, plate),
            AutoMethod::SingleCells { level, pulse } => {
                self.fit_singles(sample, parent, (level, pulse), Some(&together.anchor))
            }
            AutoMethod::Live => {
                let Anchor::Live(common) = &together.anchor else {
                    return Err(no_gate("the gate of all the samples is of another kind"));
                };
                let histogram = self.ratios(&mut sample[0], parent[0])?.histogram(common.unit());
                let cut = common.cut_of(&histogram).ok_or_else(no_cluster)?;
                self.live_outline(&self.counts(sample, parent)?, cut, *common)
            }
            _ => self.fit(&self.counts(sample, parent)?, Some(&together.anchor)),
        }
    }

    /// The dye per unit of scatter of a sample's events.
    fn ratios<S: EventSource + ?Sized>(
        &self,
        sample: &mut AutoSample<'_, S>,
        parent: Option<&EventMask>,
    ) -> Result<Ratios, GateError> {
        let mut ratios = Vec::new();
        for_each_event(
            &mut *sample.source,
            self.step.x,
            self.step.y,
            parent,
            |_, x, y| {
                let size = self.size(y);
                if size > 0.0 {
                    ratios.push(x / size);
                }
            },
        )?;
        Ok(Ratios::new(ratios))
    }

    /// What the dye of an event is measured against: its scatter, or 1 when
    /// the y axis is not one a scatter is shown on.
    fn size(&self, y: f64) -> f64 {
        if self.scatter { y } else { 1.0 }
    }

    /// Places the live gate for the samples together.
    fn fit_live<S: EventSource + ?Sized>(
        &self,
        samples: &mut [AutoSample<'_, S>],
        parents: &[Option<&EventMask>],
        kinds: &[Option<usize>],
    ) -> Result<Fitted, GateError> {
        let counts = self.counts(samples, parents)?;
        enough_events(&counts)?;
        // The samples large enough to show clusters of their own, or all.
        let mut large = large_samples(samples, parents);
        if large.is_empty() {
            large = (0..samples.len()).collect();
        }
        let (unit, histograms) = self.histograms(samples, parents, &large)?;
        let mut common = Common::of(unit, &histograms);
        if common.gap().is_none() {
            let mut few = self.few_gaps(samples, parents, &large, kinds)?;
            if few.is_empty() {
                let gaps = Common::between_each(unit, &histograms);
                let (samples, kind) = (gaps.len(), None);
                few.extend(gaps.into_iter().map(|gap| (gap, FewSamples { samples, kind })));
            }
            // The lower one of two: above the higher there may be cells that
            // the lower one leaves out as dyed.
            few.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
            let middle = few.get(few.len().saturating_sub(1) / 2);
            common = common.with_gap(middle.map(|few| few.0).or(self.step.gap), middle.map(|few| few.1));
        }
        let cut = common.cut(&histograms).ok_or_else(no_cluster)?;
        self.live_outline(&counts, cut, common)
    }

    /// What the samples have in common with those of one kind of cells that
    /// show no gap, when the gap is that of a few samples.
    fn beside_gap_of_few<S: EventSource + ?Sized>(
        &self,
        samples: &mut [AutoSample<'_, S>],
        parents: &[Option<&EventMask>],
        members: &[usize],
        plate: Common,
    ) -> Result<Common, GateError> {
        let mut large = large_samples(samples, parents);
        large.retain(|at| members.contains(at));
        let mut histograms = Vec::with_capacity(large.len());
        for at in large {
            histograms.push(
                self.ratios(&mut samples[at], parents[at])?
                    .histogram(plate.unit()),
            );
        }
        Ok(plate.beside_gap_of_few(&histograms))
    }

    /// The gap of each kind of cells whose samples show one together, for a
    /// plate that shows none. Cells of one kind can glow or take up dye more
    /// than those of another, so a gap of many samples goes first. But the
    /// gap of one kind is a better guide to the others than none, with which
    /// a group of dyed cells would pass for live ones.
    fn few_gaps<S: EventSource + ?Sized>(
        &self,
        samples: &mut [AutoSample<'_, S>],
        parents: &[Option<&EventMask>],
        large: &[usize],
        kinds: &[Option<usize>],
    ) -> Result<Vec<(f64, FewSamples)>, GateError> {
        let mut members: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for &at in large {
            if let Some(kind) = kinds.get(at).copied().flatten() {
                members.entry(kind).or_default().push(at);
            }
        }
        let mut found = Vec::new();
        for (kind, members) in members {
            let (unit, histograms) = self.histograms(samples, parents, &members)?;
            let few = FewSamples {
                samples: members.len(),
                kind: Some(kind),
            };
            found.extend(Common::between_all(unit, &histograms).map(|gap| (gap, few)));
        }
        Ok(found)
    }

    /// Places the live gate for the samples of one kind of cells together,
    /// when they show a gap of their own.
    fn fit_live_kind<S: EventSource + ?Sized>(
        &self,
        samples: &mut [AutoSample<'_, S>],
        parents: &[Option<&EventMask>],
        members: &[usize],
        plate: &Common,
    ) -> Result<Option<Fitted>, GateError> {
        let mut large = large_samples(samples, parents);
        large.retain(|at| members.contains(at));
        let (unit, histograms) = self.histograms(samples, parents, &large)?;
        let Some(common) = Common::of_kind(unit, &histograms, plate) else {
            return Ok(None);
        };
        let Some(cut) = common.cut(&histograms) else {
            return Ok(None);
        };
        let mut counts = vec![0.0; N * N];
        for &at in members {
            let own = self.counts(&mut samples[at..=at], &parents[at..=at])?;
            counts.iter_mut().zip(own).for_each(|(sum, count)| *sum += count);
        }
        match self.live_outline(&counts, cut, common) {
            Ok(fitted) => Ok(Some(fitted)),
            Err(GateError::AutoGate(_)) => Ok(None),
            Err(other) => Err(other),
        }
    }

    /// The dye per unit of scatter of some of the samples, on the axis that
    /// fits the middle one of them, and where that axis turns logarithmic.
    fn histograms<S: EventSource + ?Sized>(
        &self,
        samples: &mut [AutoSample<'_, S>],
        parents: &[Option<&EventMask>],
        of: &[usize],
    ) -> Result<(f64, Vec<Histogram>), GateError> {
        let mut widths = Vec::new();
        for &at in of {
            widths.extend(self.ratios(&mut samples[at], parents[at])?.width());
        }
        let unit = middle_width(widths);
        let mut histograms = Vec::with_capacity(of.len());
        for &at in of {
            histograms.push(self.ratios(&mut samples[at], parents[at])?.histogram(unit));
        }
        Ok((unit, histograms))
    }

    /// Everything on the low side of a line of one amount of dye per scatter.
    fn live_outline(&self, counts: &[f64], cut: LiveCut, common: Common) -> Result<Fitted, GateError> {
        let (x0, x1, y0, y1) = occupied(counts)?;
        // Where every cell is dyed, the gate is the empty part of the plot
        // between no dye and the line.
        let none = x0.min(i64::from(self.bin_x.event_bin(0.0)));
        let outline = self
            .live_corners(cut.ratio, (x0, x1, y0, y1))
            .or_else(|| self.live_corners(cut.ratio, (none, x1, y0, y1)))
            .ok_or_else(|| no_gate("no events fall on the side of the plot to keep"))?;
        Ok(Fitted {
            outline,
            clusters: cut.clusters,
            placement: cut.placement,
            check: cut.check,
            line: Some(LiveLine {
                ratio: cut.ratio,
                usual: common.gap(),
                of_kind: false,
                few: common.few(),
                per_scatter: self.scatter,
            }),
            doublets: None,
            apart: false,
            anchor: Anchor::Live(common),
        })
    }

    /// The corners of the low side of a line within these bins, or nothing
    /// when the line leaves no room for it.
    fn live_corners(&self, ratio: f64, (x0, x1, y0, y1): (i64, i64, i64, i64)) -> Option<Vec<(i64, i64)>> {
        // Where the line crosses each row, and the fewest rows that show its curve.
        let crossing = |row: i64| {
            let size = self.size(self.bin_y.bin_value(row as usize)).max(0.0);
            i64::from(self.bin_x.event_bin(ratio * size)).clamp(x0, x1)
        };
        let mut rows = vec![y0, y1];
        while rows.len() < MAX_VERTICES {
            let bend = |pair: &[i64], row: i64| {
                let along = (row - pair[0]) as f64 / (pair[1] - pair[0]) as f64;
                let straight =
                    crossing(pair[0]) as f64 + along * (crossing(pair[1]) - crossing(pair[0])) as f64;
                (crossing(row) as f64 - straight).abs()
            };
            let furthest = rows
                .windows(2)
                .flat_map(|pair| (pair[0] + 1..pair[1]).map(move |row| (bend(pair, row), row)))
                .max_by(|a, b| a.0.total_cmp(&b.0));
            match furthest {
                Some((off, row)) if off > 1.0 => rows.push(row),
                _ => break,
            }
            rows.sort_unstable();
        }
        let mut outline = vec![(x0, y1), (x0, y0)];
        for vertex in rows.into_iter().map(|row| (crossing(row), row)) {
            if vertex.0 > x0 {
                outline.push(vertex);
            }
        }
        (outline.len() >= 4).then_some(outline)
    }

    /// Outlines the single cells of the samples, without their doublets.
    fn fit_singles<S: EventSource + ?Sized>(
        &self,
        samples: &mut [AutoSample<'_, S>],
        parents: &[Option<&EventMask>],
        rule: (f64, Option<Pulse>),
        around: Option<&Anchor>,
    ) -> Result<Fitted, GateError> {
        let all: Vec<usize> = (0..samples.len()).collect();
        self.fit_singles_of(samples, parents, &all, rule, around)
    }

    /// Outlines the single cells of some of the samples together.
    fn fit_singles_of<S: EventSource + ?Sized>(
        &self,
        samples: &mut [AutoSample<'_, S>],
        parents: &[Option<&EventMask>],
        members: &[usize],
        (level, pulse): (f64, Option<Pulse>),
        around: Option<&Anchor>,
    ) -> Result<Fitted, GateError> {
        let (mut events, mut counts) = (Vec::new(), vec![0.0; N * N]);
        for &at in members {
            let own = self.counts(&mut samples[at..=at], &parents[at..=at])?;
            counts.iter_mut().zip(own).for_each(|(sum, count)| *sum += count);
            if pulse.is_some() {
                let (x, y) = (self.step.x, self.step.y);
                for_each_event(&mut *samples[at].source, x, y, parents[at], |_, x, y| {
                    events.push((x, y));
                })?;
            }
        }
        let limit = pulse.and_then(|pulse| DoubletLimit::of(pulse, &events));
        let (mode, within, apart) = match around {
            Some(Anchor::Cluster { mode, outline, .. }) => match main_outside(&counts, outline)? {
                Some(main) => (Some(main), None, true),
                None => (Some(*mode), Some(outline.as_slice()), false),
            },
            _ => (None, None, false),
        };
        let whole = Fitted {
            apart,
            ..fit_cluster(&counts, Some(level), mode, within, |_| true)?
        };
        let Some(limit) = limit else {
            return Ok(whole);
        };
        let singles = fit_cluster(&counts, Some(level), mode, within, |cell| {
            let (x, y) = (self.bin_x.bin_value(cell % N), self.bin_y.bin_value(cell / N));
            !limit.takes(x, y)
        })?;
        // Other samples find their own cluster by the whole of this one: where
        // the cells of most are small, the large ones of another lie among
        // the doublets.
        Ok(Fitted {
            doublets: Some(limit),
            apart,
            anchor: whole.anchor,
            ..singles
        })
    }

    /// The outline a sample with few events borrows from the samples of its
    /// kind of cells, when they have enough together.
    fn fit_singles_kind<S: EventSource + ?Sized>(
        &self,
        samples: &mut [AutoSample<'_, S>],
        parents: &[Option<&EventMask>],
        members: &[usize],
        rule: (f64, Option<Pulse>),
        around: &Anchor,
        min_events: u64,
    ) -> Result<Option<Fitted>, GateError> {
        let events = |at: usize| parents[at].map_or(samples[at].source.event_count(), EventMask::count);
        if members.iter().map(|&at| events(at)).sum::<u64>() < min_events {
            return Ok(None);
        }
        match self.fit_singles_of(samples, parents, members, rule, Some(around)) {
            Ok(fitted) => Ok(Some(fitted)),
            Err(GateError::AutoGate(_)) => Ok(None),
            Err(other) => Err(other),
        }
    }

    /// Outlines the cells of the samples, without their debris.
    fn fit_cells<S: EventSource + ?Sized>(
        &self,
        samples: &mut [AutoSample<'_, S>],
        parents: &[Option<&EventMask>],
        level: f64,
        plate: Option<&Plate>,
    ) -> Result<Fitted, GateError> {
        let region = match self.log_grid() {
            Some(grid) => {
                let region = self.survey(&grid, samples, parents)?.region(plate);
                region.map(|region| (grid, region))
            }
            None => None,
        };
        let Some((grid, region)) = region else {
            return fit_cluster(&self.counts(samples, parents)?, Some(level), None, None, |_| true);
        };
        // The events that are not debris, and those of them in the cells' own cluster.
        let (mut counts, mut held) = (vec![0.0; N * N], vec![0.0; N * N]);
        for (sample, parent) in samples.iter_mut().zip(parents) {
            for_each_event(
                &mut *sample.source,
                self.step.x,
                self.step.y,
                *parent,
                |_, x, y| {
                    let (cx, cy) = (self.bin_x.event_bin(x), self.bin_y.event_bin(y));
                    if cx != NO_BIN && cy != NO_BIN && region.keeps(&grid, x, y) {
                        let cell = usize::from(cy) * N + usize::from(cx);
                        counts[cell] += 1.0;
                        if region.holds(&grid, x, y) {
                            held[cell] += 1.0;
                        }
                    }
                },
            )?;
        }
        let mut fitted = fit_held(&counts, &held, level, |cell| {
            region.reaches(
                &grid,
                self.bin_x.bin_value(cell % N),
                self.bin_y.bin_value(cell / N),
            )
        })?;
        fitted.clusters = region.clusters;
        fitted.check = if region.on_debris {
            Some(Check::OnDebris)
        } else {
            region.elsewhere.then_some(Check::Elsewhere)
        };
        Ok(fitted)
    }

    /// Fits the step's gate to the counts: from nothing, or around what a
    /// fit to more samples found.
    fn fit(&self, counts: &[f64], around: Option<&Anchor>) -> Result<Fitted, GateError> {
        let cell = |point: &[f64; 2]| {
            usize::from(self.bin_y.event_bin(point[1])) * N + usize::from(self.bin_x.event_bin(point[0]))
        };
        match (&self.step.method, around) {
            (AutoMethod::Split { keep, spread }, None) => fit_split(counts, *keep, *spread, None),
            (AutoMethod::Split { keep, spread }, Some(Anchor::Split(cut))) => {
                fit_split(counts, *keep, *spread, Some(cut))
            }
            (AutoMethod::Cluster { level, seed }, None) => {
                fit_cluster(counts, Some(*level), seed.as_ref().map(cell), None, |_| true)
            }
            (AutoMethod::Cells { level } | AutoMethod::SingleCells { level, .. }, None) => {
                fit_cluster(counts, Some(*level), None, None, |_| true)
            }
            (AutoMethod::Contour { through }, None) => {
                fit_cluster(counts, None, Some(cell(through)), None, |_| true)
            }
            (_, Some(Anchor::Cluster { mode, level, outline })) => {
                fit_cluster(counts, Some(*level), Some(*mode), Some(outline), |_| true)
            }
            (AutoMethod::Live, None) | (_, Some(Anchor::Split(_) | Anchor::Live(_))) => {
                Err(no_gate("the gate of all the samples is of another kind"))
            }
        }
    }

    /// The outline as a gate in data units, each vertex in the middle of its cell.
    fn gate(&self, fitted: &Fitted) -> Gate {
        let vertices = fitted
            .outline
            .iter()
            .map(|&(vx, vy)| {
                [
                    self.bin_x.bin_value(vx as usize),
                    self.bin_y.bin_value(vy as usize),
                ]
            })
            .collect();
        Gate::polygon(self.step.x, self.step.y, vertices)
    }
}

/// The events of the sample's population that an automatic gate selects,
/// for a series that is placed in more than one call.
pub fn auto_members<S: EventSource + ?Sized>(
    gate: &Gate,
    sample: &mut AutoSample<'_, S>,
) -> Result<EventMask, GateError> {
    let parent = sample.parent;
    members_of(gate, sample, parent)
}

/// The events of the sample's parent population that the gate selects.
fn members_of<S: EventSource + ?Sized>(
    gate: &Gate,
    sample: &mut AutoSample<'_, S>,
    parent: Option<&EventMask>,
) -> Result<EventMask, GateError> {
    let prepared = gate.prepare(sample.scales)?;
    let events = usize::try_from(sample.source.event_count())
        .map_err(|_| GateError::TooManyEvents(sample.source.event_count()))?;
    let (x, y) = gate.parameters();
    let mut members = EventMask::new(events);
    for_each_event(&mut *sample.source, x, y.unwrap_or(x), parent, |event, x, y| {
        if prepared.contains(x, y) {
            members.insert(event);
        }
    })?;
    Ok(members)
}

/// Calls `visit` with the index and the two values of every event of the
/// parent population, a block at a time, and returns how many there were.
pub(crate) fn for_each_event<S: EventSource + ?Sized>(
    source: &mut S,
    x: ParameterId,
    y: ParameterId,
    parent: Option<&EventMask>,
    mut visit: impl FnMut(usize, f64, f64),
) -> Result<u64, GateError> {
    let events =
        usize::try_from(source.event_count()).map_err(|_| GateError::TooManyEvents(source.event_count()))?;
    if parent.is_some_and(|p| p.len() != events) {
        return Err(GateError::StaleEvaluation);
    }
    let block = CHUNK_EVENTS.min(events);
    let (mut xs, mut ys) = (vec![0.0; block], vec![0.0; block]);
    let mut visited = 0;
    let mut first = 0;
    while first < events {
        let len = block.min(events - first);
        source
            .read(x, first as u64, &mut xs[..len])
            .map_err(GateError::Source)?;
        source
            .read(y, first as u64, &mut ys[..len])
            .map_err(GateError::Source)?;
        for i in 0..len {
            if parent.is_none_or(|p| p.contains(first + i)) {
                visit(first + i, xs[i], ys[i]);
                visited += 1;
            }
        }
        first += len;
    }
    Ok(visited)
}

/// The samples with enough events for clusters of their own.
fn large_samples<S: EventSource + ?Sized>(
    samples: &[AutoSample<'_, S>],
    parents: &[Option<&EventMask>],
) -> Vec<usize> {
    let events = |at: usize| parents[at].map_or(samples[at].source.event_count(), EventMask::count);
    (0..samples.len())
        .filter(|&at| events(at) >= OWN_FIT_EVENTS)
        .collect()
}

/// An outline on the grid and how it was found.
#[derive(Clone)]
pub(crate) struct Fitted {
    pub(crate) outline: Vec<(i64, i64)>,
    clusters: usize,
    placement: Placement,
    check: Option<Check>,
    line: Option<LiveLine>,
    doublets: Option<DoubletLimit>,
    /// Fitted around the sample's own main cluster, away from the others'.
    apart: bool,
    anchor: Anchor,
}

/// What a fit found on the plot, to fit one sample around the same thing.
#[derive(Clone)]
enum Anchor {
    /// The peak cell of the outlined cluster, the level of its outline and
    /// the outline itself.
    Cluster {
        mode: usize,
        level: f64,
        outline: Vec<(i64, i64)>,
    },
    /// The line of a split.
    Split(Cut),
    /// What the samples have in common on a viability dye.
    Live(Common),
}

/// The line of a split, on the plot turned so that the kept side is low.
#[derive(Clone, Copy)]
struct Cut {
    /// The direction across the cut: a unit vector with a positive x.
    across: (f64, f64),
    /// Where the kept cluster peaks, in steps across the cut.
    peak: usize,
    /// Where the next cluster peaks, when the cut sits in a valley.
    next: Option<usize>,
    /// Where the line is, in steps across the cut.
    line: f64,
}

/// The counts without the outermost rows and columns, where events beyond
/// the ends of an axis pile up and would pass for a cluster.
pub(crate) fn interior(counts: &[f64]) -> Vec<f64> {
    let mut inner = counts.to_vec();
    for i in 0..N {
        inner[i] = 0.0;
        inner[(N - 1) * N + i] = 0.0;
        inner[i * N] = 0.0;
        inner[i * N + N - 1] = 0.0;
    }
    inner
}

/// Smoothing for this many events, in grid steps: more for fewer events.
fn sigma_for(events: f64) -> f64 {
    (2.0 * (events.max(1.0) / 1e5).powf(-1.0 / 6.0)).clamp(1.5, 6.0)
}

fn kernel(sigma: f64) -> Vec<f64> {
    let radius = (3.0 * sigma).ceil() as i64;
    let mut weights: Vec<f64> = (-radius..=radius)
        .map(|i| (-0.5 * (i as f64 / sigma).powi(2)).exp())
        .collect();
    let sum: f64 = weights.iter().sum();
    weights.iter_mut().for_each(|w| *w /= sum);
    weights
}

/// A line of values smoothed with a Gaussian, zero beyond its ends.
pub(crate) fn smooth(values: &[f64], sigma: f64) -> Vec<f64> {
    let weights = kernel(sigma);
    let radius = weights.len() / 2;
    (0..values.len())
        .map(|i| {
            let from = i.saturating_sub(radius);
            let to = (i + radius + 1).min(values.len());
            (from..to).map(|j| values[j] * weights[j + radius - i]).sum()
        })
        .collect()
}

/// The grid smoothed with a Gaussian, zero beyond its edges.
pub(crate) fn blur(cells: &[f64], sigma: f64) -> Vec<f64> {
    let mut rows = Vec::with_capacity(N * N);
    for row in cells.chunks(N) {
        rows.extend(smooth(row, sigma));
    }
    let mut out = vec![0.0; N * N];
    let mut column = vec![0.0; N];
    for x in 0..N {
        for y in 0..N {
            column[y] = rows[y * N + x];
        }
        for (y, value) in smooth(&column, sigma).into_iter().enumerate() {
            out[y * N + x] = value;
        }
    }
    out
}

/// The cells beside a cell: the four that share an edge, or all eight.
fn neighbours(cell: usize, diagonal: bool) -> impl Iterator<Item = usize> {
    const STEPS: [(i64, i64); 8] = [
        (1, 0),
        (-1, 0),
        (0, 1),
        (0, -1),
        (1, 1),
        (1, -1),
        (-1, 1),
        (-1, -1),
    ];
    let (x, y) = ((cell % N) as i64, (cell / N) as i64);
    let n = N as i64;
    STEPS
        .into_iter()
        .take(if diagonal { 8 } else { 4 })
        .filter_map(move |(dx, dy)| {
            let (nx, ny) = (x + dx, y + dy);
            (nx >= 0 && nx < n && ny >= 0 && ny < n).then(|| (ny * n + nx) as usize)
        })
}

pub(crate) fn highest(cells: &[f64]) -> usize {
    let mut best = 0;
    for (i, value) in cells.iter().enumerate() {
        if *value > cells[best] {
            best = i;
        }
    }
    best
}

/// Walks uphill from a cell to the peak above it.
fn climb(density: &[f64], mut cell: usize) -> usize {
    loop {
        let mut best = cell;
        for next in neighbours(cell, true) {
            if density[next] > density[best] {
                best = next;
            }
        }
        if best == cell {
            return cell;
        }
        cell = best;
    }
}

/// A cluster: a peak of the density and the cells that drain to it.
pub(crate) struct Basin {
    pub(crate) peak_cell: usize,
    peak: f64,
    pub(crate) mass: f64,
}

pub(crate) struct Basins {
    /// The basin of each cell, or [`NONE`].
    pub(crate) label: Vec<u32>,
    pub(crate) basins: Vec<Basin>,
    /// The events of the plot, in clusters or not.
    total: f64,
}

impl Basins {
    /// The basins that hold a real share of the events, lowest x first.
    pub(crate) fn significant(&self) -> Vec<usize> {
        let mut found: Vec<usize> = (0..self.basins.len())
            .filter(|&b| self.basins[b].mass >= SIGNIFICANT * self.total)
            .collect();
        if found.is_empty() {
            found.extend(
                (0..self.basins.len()).max_by(|&a, &b| self.basins[a].mass.total_cmp(&self.basins[b].mass)),
            );
        }
        found.sort_by_key(|&b| self.basins[b].peak_cell % N);
        found
    }
}

fn find(parent: &mut [u32], mut basin: u32) -> u32 {
    while parent[basin as usize] != basin {
        let up = parent[basin as usize];
        parent[basin as usize] = parent[up as usize];
        basin = up;
    }
    basin
}

/// Divides the density into clusters. Cells are flooded from the highest
/// down, each joining the basin of its highest neighbour. Where two basins
/// meet, the lower peak is merged into the higher one unless it stands well
/// above the saddle between them.
pub(crate) fn watershed(density: &[f64], mass: &[f64]) -> Basins {
    let top = density[highest(density)];
    let mut order: Vec<usize> = (0..N * N)
        .filter(|&i| density[i] > 0.0 && density[i] >= FLOOR * top)
        .collect();
    order.sort_unstable_by(|&a, &b| density[b].total_cmp(&density[a]).then(a.cmp(&b)));

    let mut label = vec![NONE; N * N];
    let mut parent: Vec<u32> = Vec::new();
    let mut peaks: Vec<(usize, f64)> = Vec::new();
    for &cell in &order {
        let mut roots: Vec<u32> = Vec::with_capacity(4);
        let mut steepest: Option<(f64, u32)> = None;
        for next in neighbours(cell, false) {
            if label[next] == NONE {
                continue;
            }
            let root = find(&mut parent, label[next]);
            if steepest.is_none_or(|(height, _)| density[next] > height) {
                steepest = Some((density[next], root));
            }
            if !roots.contains(&root) {
                roots.push(root);
            }
        }
        let Some((_, uphill)) = steepest else {
            label[cell] = parent.len() as u32;
            parent.push(parent.len() as u32);
            peaks.push((cell, density[cell]));
            continue;
        };
        let mut tallest = roots[0];
        for &root in &roots {
            if peaks[root as usize].1 > peaks[tallest as usize].1 {
                tallest = root;
            }
        }
        for &root in &roots {
            let peak = peaks[root as usize].1;
            if root != tallest && peak - density[cell] < PROMINENCE * peak {
                parent[root as usize] = tallest;
            }
        }
        label[cell] = find(&mut parent, uphill);
    }

    let mut index = vec![NONE; parent.len()];
    let mut basins = Vec::new();
    for cell in 0..N * N {
        if label[cell] == NONE {
            continue;
        }
        let root = find(&mut parent, label[cell]) as usize;
        if index[root] == NONE {
            index[root] = basins.len() as u32;
            basins.push(Basin {
                peak_cell: peaks[root].0,
                peak: peaks[root].1,
                mass: 0.0,
            });
        }
        label[cell] = index[root];
        basins[index[root] as usize].mass += mass[cell];
    }
    Basins {
        label,
        basins,
        total: mass.iter().sum(),
    }
}

/// The convex hull of grid points, counter-clockwise.
fn hull(mut points: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    fn cross(o: (i64, i64), a: (i64, i64), b: (i64, i64)) -> i64 {
        (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0)
    }
    fn half(points: impl Iterator<Item = (i64, i64)>) -> Vec<(i64, i64)> {
        let mut chain: Vec<(i64, i64)> = Vec::new();
        for p in points {
            while chain.len() >= 2 && cross(chain[chain.len() - 2], chain[chain.len() - 1], p) <= 0 {
                chain.pop();
            }
            chain.push(p);
        }
        chain.pop();
        chain
    }
    points.sort_unstable();
    points.dedup();
    if points.len() < 3 {
        return points;
    }
    let mut out = half(points.iter().copied());
    out.extend(half(points.iter().rev().copied()));
    out
}

/// Drops the corners that matter least until the outline is short enough
/// to edit by hand.
fn simplify(mut outline: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    while outline.len() > 4 {
        let n = outline.len();
        let corner = |i: usize| {
            let (a, b, c) = (outline[(i + n - 1) % n], outline[i], outline[(i + 1) % n]);
            ((b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)).abs()
        };
        let Some(least) = (0..n).min_by_key(|&i| corner(i)) else {
            break;
        };
        if n <= MAX_VERTICES && corner(least) >= MIN_CORNER {
            break;
        }
        outline.remove(least);
    }
    outline
}

/// Whether a convex outline, in either direction, holds a point or has it
/// on its edge.
pub(crate) fn encloses(outline: &[(i64, i64)], point: (i64, i64)) -> bool {
    let n = outline.len();
    let side = |i: usize| {
        let (a, b) = (outline[i], outline[(i + 1) % n]);
        (b.0 - a.0) * (point.1 - a.1) - (b.1 - a.1) * (point.0 - a.0)
    };
    n >= 3 && ((0..n).all(|i| side(i) >= 0) || (0..n).all(|i| side(i) <= 0))
}

pub(crate) fn enough_events(inner: &[f64]) -> Result<f64, GateError> {
    let total: f64 = inner.iter().sum();
    if total < MIN_EVENTS {
        return Err(no_gate(format!(
            "the plot holds {total} events between the ends of its axes, too few to place a gate from"
        )));
    }
    Ok(total)
}

/// Outlines the cluster around `seed`, or the one with the most events.
/// Without a level the outline passes through the seed. With `within`, the
/// seed is the peak of the same cluster in a fit to more samples and
/// `within` is its outline there: a cluster that peaks outside that outline
/// is not taken for the same one. The outline is drawn around the cells that
/// `reached` does not refuse.
fn fit_cluster(
    counts: &[f64],
    level: Option<f64>,
    seed: Option<usize>,
    within: Option<&[(i64, i64)]>,
    reached: impl Fn(usize) -> bool,
) -> Result<Fitted, GateError> {
    let inner = interior(counts);
    let total = enough_events(&inner)?;
    let density = blur(&inner, sigma_for(total));
    let start = match seed {
        Some(cell) if cell < N * N => cell,
        Some(_) => return Err(no_gate("the point to gate around is not a number")),
        None => highest(&blur(&inner, COARSE_SIGMA)),
    };
    let basins = watershed(&density, &inner);
    // The basins that make up the cluster, and the highest point among them.
    let (own, mode): (Vec<bool>, usize) = match within {
        // Around a cluster more samples share: every part of this sample's
        // density that peaks inside their outline.
        Some(outline) => {
            let own: Vec<bool> = basins
                .basins
                .iter()
                .map(|b| encloses(outline, ((b.peak_cell % N) as i64, (b.peak_cell / N) as i64)))
                .collect();
            let top = (0..own.len())
                .filter(|&b| own[b])
                .max_by(|&a, &b| basins.basins[a].peak.total_cmp(&basins.basins[b].peak));
            let Some(top) = top else {
                return Err(no_gate(
                    "the sample has no cluster where the other samples have theirs",
                ));
            };
            (own, basins.basins[top].peak_cell)
        }
        // The top of the whole cluster above the start, not of a ripple on its side.
        None => {
            let reached = climb(&density, start);
            if density[reached] <= 0.0 {
                return Err(no_gate("there are no events near the point to gate around"));
            }
            match basins.label[reached] {
                NONE => (Vec::new(), reached),
                label => (
                    (0..basins.basins.len()).map(|b| b == label as usize).collect(),
                    basins.basins[label as usize].peak_cell,
                ),
            }
        }
    };
    let through = (level.is_none()).then_some(((start % N) as i64, (start / N) as i64));
    // Just under the density at the seed, so that the seed's own cell is inside.
    let level = level.unwrap_or((density[start] / density[mode] * (1.0 - 1e-9)).min(MAX_LEVEL));
    Ok(outline_of(&density, &basins, &own, mode, level, through, reached))
}

/// The peak of the cluster that is both the densest and more than half of the
/// events, when it lies outside this outline.
///
/// Small cells on a plate of larger ones lie outside the outline of the
/// plate's single cells, and their doublets inside it.
fn main_outside(counts: &[f64], outline: &[(i64, i64)]) -> Result<Option<usize>, GateError> {
    let inner = interior(counts);
    let total = enough_events(&inner)?;
    let basins = watershed(&blur(&inner, sigma_for(total)), &inner).basins;
    let main = basins.iter().max_by(|a, b| a.peak.total_cmp(&b.peak));
    Ok(main
        .filter(|main| main.mass > 0.5 * total)
        .map(|main| main.peak_cell)
        .filter(|&peak| !encloses(outline, ((peak % N) as i64, (peak / N) as i64))))
}

/// Outlines the cluster made up of every part of the density whose events
/// are mostly among those `held`, or the one with the most events when none's are.
/// The outline takes in no cell that `reached` refuses.
fn fit_held(
    counts: &[f64],
    held: &[f64],
    level: f64,
    reached: impl Fn(usize) -> bool,
) -> Result<Fitted, GateError> {
    let inner = interior(counts);
    let total = enough_events(&inner)?;
    let density = blur(&inner, sigma_for(total));
    let basins = watershed(&density, &inner);
    let mut held_mass = vec![0.0; basins.basins.len()];
    for (&label, &count) in basins.label.iter().zip(held) {
        if label != NONE {
            held_mass[label as usize] += count;
        }
    }
    let own: Vec<bool> = basins
        .basins
        .iter()
        .zip(&held_mass)
        .map(|(basin, held)| *held > 0.5 * basin.mass)
        .collect();
    let top = (0..own.len())
        .filter(|&b| own[b])
        .max_by(|&a, &b| basins.basins[a].mass.total_cmp(&basins.basins[b].mass));
    match top {
        Some(top) => Ok(outline_of(
            &density,
            &basins,
            &own,
            basins.basins[top].peak_cell,
            level,
            None,
            reached,
        )),
        None => fit_cluster(counts, Some(level), None, None, |_| true),
    }
}

/// The outline around the peak `mode`, where the density falls to `level` of
/// the peak's, within the basins that are the cluster's `own`.
pub(crate) fn outline_of(
    density: &[f64],
    basins: &Basins,
    own: &[bool],
    mode: usize,
    level: f64,
    through: Option<(i64, i64)>,
    reached: impl Fn(usize) -> bool,
) -> Fitted {
    let peak = density[mode];
    // The cells joined to the peak that are dense enough and drain to it.
    let inside = |cell: usize| {
        let label = basins.label[cell];
        density[cell] >= level * peak && (own.is_empty() || (label != NONE && own[label as usize]))
    };
    let mut seen = vec![false; N * N];
    let mut stack = vec![mode];
    let mut region = Vec::new();
    seen[mode] = true;
    while let Some(cell) = stack.pop() {
        if cell == mode || reached(cell) {
            region.push(((cell % N) as i64, (cell / N) as i64));
        }
        for next in neighbours(cell, false) {
            if !seen[next] && inside(next) {
                seen[next] = true;
                stack.push(next);
            }
        }
    }

    let mut outline = simplify(hull(region.clone()));
    if let Some(point) = through {
        // Dropping corners may have left the point just outside.
        outline.push(point);
        outline = hull(outline);
    }
    if outline.len() < 3 {
        // A cluster one cell wide: box it.
        let last = N as i64 - 1;
        let (x0, x1) = (
            region.iter().map(|p| p.0).min().unwrap_or(0),
            region.iter().map(|p| p.0).max().unwrap_or(0),
        );
        let (y0, y1) = (
            region.iter().map(|p| p.1).min().unwrap_or(0),
            region.iter().map(|p| p.1).max().unwrap_or(0),
        );
        let (x0, x1, y0, y1) = (
            (x0 - 1).max(0),
            (x1 + 1).min(last),
            (y0 - 1).max(0),
            (y1 + 1).min(last),
        );
        outline = vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
    }
    Fitted {
        line: None,
        doublets: None,
        apart: false,
        anchor: Anchor::Cluster {
            mode,
            level,
            outline: outline.clone(),
        },
        outline,
        clusters: basins.significant().len(),
        placement: Placement::Outline,
        check: None,
    }
}

/// Cuts the plot along a line and keeps one side: a line of its own, or
/// the line `around` moved to where this plot's own events put it.
fn fit_split(counts: &[f64], keep: Side, spread: f64, around: Option<&Cut>) -> Result<Fitted, GateError> {
    match keep {
        Side::Low => fit_low(counts, spread, around),
        Side::High => {
            // Mirror the plot left to right, keep the low side, mirror back.
            let mut mirrored = vec![0.0; N * N];
            for cell in 0..N * N {
                mirrored[cell - cell % N + (N - 1 - cell % N)] = counts[cell];
            }
            let mut fitted = fit_low(&mirrored, spread, around)?;
            for vertex in &mut fitted.outline {
                vertex.0 = N as i64 - 1 - vertex.0;
            }
            Ok(fitted)
        }
    }
}

/// The line of a split found from the plot alone: across the tilt of the
/// lowest cluster, between its peak and the next cluster's.
fn find_cut(inner: &[f64], density: &[f64]) -> Result<(Cut, usize), GateError> {
    let basins = watershed(density, inner);
    let significant = basins.significant();
    let Some(&kept) = significant.first() else {
        return Err(no_gate("no cluster of events was found on the plot"));
    };

    // The tilt of the kept cluster: how its x moves with its y, from its core.
    let core_floor = 0.5 * basins.basins[kept].peak;
    let core: Vec<usize> = (0..N * N)
        .filter(|&c| basins.label[c] == kept as u32 && density[c] >= core_floor && inner[c] > 0.0)
        .collect();
    let weight: f64 = core.iter().map(|&c| inner[c]).sum();
    let peak_cell = basins.basins[kept].peak_cell;
    let (mut mean_x, mut mean_y) = ((peak_cell % N) as f64, (peak_cell / N) as f64);
    let (mut cov_xy, mut var_y) = (0.0, 0.0);
    if weight > 0.0 {
        mean_x = core.iter().map(|&c| inner[c] * (c % N) as f64).sum::<f64>() / weight;
        mean_y = core.iter().map(|&c| inner[c] * (c / N) as f64).sum::<f64>() / weight;
        for &c in &core {
            let (dx, dy) = ((c % N) as f64 - mean_x, (c / N) as f64 - mean_y);
            cov_xy += inner[c] * dx * dy;
            var_y += inner[c] * dy * dy;
        }
    }
    let slope = if var_y > 0.0 {
        (cov_xy / var_y).clamp(-2.0, 2.0)
    } else {
        0.0
    };
    let length = (1.0 + slope * slope).sqrt();
    let across = (1.0 / length, -slope / length);

    let at = |x: f64, y: f64| step_across(across, x, y);
    let peak = at(mean_x, mean_y);
    let next = significant
        .get(1)
        .map(|&b| basins.basins[b].peak_cell)
        .map(|cell| at((cell % N) as f64, (cell / N) as f64))
        .filter(|&next| next > at((peak_cell % N) as f64, (peak_cell / N) as f64) + 1);
    let peak = if next.is_some() {
        at((peak_cell % N) as f64, (peak_cell / N) as f64)
    } else {
        peak
    };
    let line = 0.0;
    Ok((
        Cut {
            across,
            peak,
            next,
            line,
        },
        significant.len(),
    ))
}

/// Where a grid point falls across a cut, in whole steps from a start that
/// no point of the grid falls before.
fn step_across(across: (f64, f64), x: f64, y: f64) -> usize {
    let low = (-(N as f64) * across.1.abs() - 8.0).floor();
    (x * across.0 + y * across.1 - low) as usize
}

/// The box around all the events, a little wider: the first and last column,
/// then the first and last row.
fn occupied(counts: &[f64]) -> Result<(i64, i64, i64, i64), GateError> {
    let held = |cell: usize| counts[cell] > 0.0;
    let columns: Vec<usize> = (0..N).filter(|&x| (0..N).any(|y| held(y * N + x))).collect();
    let rows: Vec<usize> = (0..N).filter(|&y| (0..N).any(|x| held(y * N + x))).collect();
    let (Some(&x0), Some(&x1), Some(&y0), Some(&y1)) =
        (columns.first(), columns.last(), rows.first(), rows.last())
    else {
        return Err(no_gate("the plot holds no events"));
    };
    let (from, to) = (
        |at: usize| at.saturating_sub(PAD) as i64,
        |at: usize| (at + PAD).min(N - 1) as i64,
    );
    Ok((from(x0), to(x1), from(y0), to(y1)))
}

fn fit_low(counts: &[f64], spread: f64, around: Option<&Cut>) -> Result<Fitted, GateError> {
    let inner = interior(counts);
    let total = enough_events(&inner)?;
    let sigma = sigma_for(total);
    let (cut, clusters) = match around {
        Some(cut) => (*cut, 1 + usize::from(cut.next.is_some())),
        None => find_cut(&inner, &blur(&inner, sigma))?,
    };
    let across = cut.across;

    // The events measured across the cut: a histogram one grid step wide.
    let mut profile = vec![0.0; (2.0 * (N as f64) * (across.0 + across.1.abs())) as usize + 32];
    for (cell, &count) in inner.iter().enumerate() {
        if count > 0.0 {
            profile[step_across(across, (cell % N) as f64, (cell / N) as f64)] += count;
        }
    }

    let (line, placement) = match (cut.next, around) {
        // Between two clusters: the middle of the bottom of the valley.
        (Some(next), None) => {
            let smoothed = smooth(&profile, sigma);
            let bottom = smoothed[cut.peak..=next]
                .iter()
                .copied()
                .fold(f64::INFINITY, f64::min);
            let top = smoothed.iter().copied().fold(0.0, f64::max);
            let flat = |i: &usize| smoothed[*i] <= bottom + 1e-6 * top;
            let first = (cut.peak..=next).find(flat).unwrap_or(cut.peak);
            let last = (cut.peak..=next).rev().find(flat).unwrap_or(next);
            ((first + last) as f64 / 2.0 + 0.5, Placement::Valley)
        }
        // The valley of more samples, moved with this sample's own peaks:
        // as far between them as it is between theirs. How many events sit
        // on either side does not move it, only where the clusters are.
        (Some(next), Some(_)) => {
            let smoothed = smooth(&profile, sigma);
            let edge = cut.line.floor() as usize;
            // The highest point of a stretch, if it is a peak of this
            // sample's own: enough events, and not the slope of the other side.
            let own_peak = |from: usize, to: usize, slope_end: usize| {
                let to = to.min(smoothed.len() - 1);
                if from > to || profile[from..=to].iter().sum::<f64>() < MIN_EVENTS {
                    return None;
                }
                let mut best = from;
                for i in from..=to {
                    if smoothed[i] > smoothed[best] {
                        best = i;
                    }
                }
                (best != slope_end.min(to)).then_some(best as f64 + 0.5)
            };
            let kept_to = (cut.peak + PEAK_REACH).min(edge.saturating_sub(1));
            let next_from = next.saturating_sub(PEAK_REACH).max(edge + 1);
            let kept = own_peak(cut.peak.saturating_sub(PEAK_REACH), kept_to, kept_to);
            let other = own_peak(next_from, next + PEAK_REACH, next_from);
            let (kept_before, other_before) = (cut.peak as f64 + 0.5, next as f64 + 0.5);
            let line = match (kept, other) {
                (Some(kept), Some(other)) if other > kept => {
                    kept + (cut.line - kept_before) / (other_before - kept_before) * (other - kept)
                }
                (Some(kept), _) => cut.line + kept - kept_before,
                (None, Some(other)) => cut.line + other - other_before,
                (None, None) => {
                    return Err(no_gate(
                        "the sample has no cluster where the other samples have theirs",
                    ));
                }
            };
            (line, Placement::Valley)
        }
        // One cluster: so many of its widths past its peak. The width is
        // taken on the side away from the cut, where nothing else adds to it.
        (None, _) => {
            let blurred = (sigma / 2.0).max(0.75);
            let smoothed = smooth(&profile, blurred);
            let reach = if around.is_some() { PEAK_REACH } else { 3 };
            let from = cut.peak.saturating_sub(reach);
            let mut peak = from;
            for i in from..(cut.peak + reach + 1).min(smoothed.len()) {
                if smoothed[i] > smoothed[peak] {
                    peak = i;
                }
            }
            if smoothed[peak] <= 0.0 {
                return Err(no_gate(
                    "the sample has no cluster where the other samples have theirs",
                ));
            }
            let half = smoothed[peak] / 2.0;
            let mut below = peak;
            while below > 0 && smoothed[below] > half {
                below -= 1;
            }
            let mut width = (peak - below) as f64;
            if below < peak && smoothed[below + 1] > smoothed[below] {
                width -= (half - smoothed[below]) / (smoothed[below + 1] - smoothed[below]);
            }
            // Half the width at half the height of a normal curve is 1.1774
            // standard deviations, and the smoothing added its own.
            let deviation = ((width / 1.1774).powi(2) - blurred * blurred).max(0.25).sqrt();
            (peak as f64 + 0.5 + spread * deviation, Placement::Spread)
        }
    };
    let at_line = (line.max(0.0) as usize).min(profile.len());
    let edge: f64 = profile[at_line.saturating_sub(EDGE)..(at_line + EDGE).min(profile.len())]
        .iter()
        .sum();
    let check = (edge >= EDGE_SHARE * total).then(|| Check::Edge {
        percent: (100.0 * edge / total).round() as u8,
    });
    let low = (-(N as f64) * across.1.abs() - 8.0).floor();
    let over = |x: f64, y: f64| x * across.0 + y * across.1 - low - line;

    // Everything on the kept side: the box around all the events, cut by the line.
    let (x0, x1, y0, y1) = occupied(counts)?;
    let (x0, x1, y0, y1) = (x0 as f64, x1 as f64, y0 as f64, y1 as f64);
    let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
    let mut clipped: Vec<(f64, f64)> = Vec::with_capacity(6);
    for (i, &a) in corners.iter().enumerate() {
        let b = corners[(i + 1) % corners.len()];
        let (da, db) = (over(a.0, a.1), over(b.0, b.1));
        if da <= 0.0 {
            clipped.push(a);
        }
        if (da < 0.0 && db > 0.0) || (da > 0.0 && db < 0.0) {
            let t = da / (da - db);
            clipped.push((a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1)));
        }
    }
    let last = N as i64 - 1;
    let mut outline: Vec<(i64, i64)> = Vec::with_capacity(clipped.len());
    for (x, y) in clipped {
        let vertex = (
            (x.round() as i64).clamp(0, last),
            (y.round() as i64).clamp(0, last),
        );
        if outline.last() != Some(&vertex) {
            outline.push(vertex);
        }
    }
    if outline.len() > 1 && outline.first() == outline.last() {
        outline.pop();
    }
    if outline.len() < 3 {
        return Err(no_gate("no events fall on the side of the plot to keep"));
    }
    Ok(Fitted {
        outline,
        clusters,
        placement,
        check,
        line: None,
        doublets: None,
        apart: false,
        anchor: Anchor::Split(Cut { line, ..cut }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scale::{BiexSettings, Scale};
    use crate::source::Columns;
    use crate::tree::{GatingTree, PopulationId};

    /// A small repeatable generator: no test here depends on a seed from outside.
    struct Random(u64);

    impl Random {
        fn uniform(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }

        fn normal(&mut self) -> f64 {
            let (u, v) = (self.uniform().max(1e-300), self.uniform());
            (-2.0 * u.ln()).sqrt() * (2.0 * std::f64::consts::PI * v).cos()
        }
    }

    /// Adds `n` events of a blob to the two columns.
    fn blob(
        random: &mut Random,
        columns: &mut [Vec<f64>; 2],
        n: usize,
        centre: [f64; 2],
        sd: [f64; 2],
        tilt: f64,
    ) {
        for _ in 0..n {
            let (a, b) = (random.normal(), random.normal());
            columns[0].push(centre[0] + sd[0] * a + tilt * sd[1] * b);
            columns[1].push(centre[1] + sd[1] * b);
        }
    }

    fn linear() -> Scales {
        let scale = Scale::linear(0.0, 262_144.0).unwrap();
        Scales::new().with(0, scale.clone()).with(1, scale)
    }

    /// Members of the gate among the events from `from` to `to`.
    fn inside(gate: &Gate, scales: &Scales, columns: &[Vec<f64>; 2], from: usize, to: usize) -> usize {
        let prepared = gate.prepare(scales).unwrap();
        (from..to)
            .filter(|&i| prepared.contains(columns[0][i], columns[1][i]))
            .count()
    }

    fn run(step: &AutoStep, scales: &Scales, columns: &[Vec<f64>; 2]) -> Result<AutoGate, GateError> {
        let mut source = Columns::new(columns.to_vec()).unwrap();
        let mut samples = [AutoSample {
            scales,
            source: &mut source,
            parent: None,
        }];
        auto_gate(step, &mut samples)
    }

    /// 20,000 cells, 4,000 debris events near the origin and 1,000 strays.
    fn cells_and_debris() -> [Vec<f64>; 2] {
        let mut random = Random(0x5EED);
        let mut columns = [Vec::new(), Vec::new()];
        blob(
            &mut random,
            &mut columns,
            20_000,
            [100_000.0, 80_000.0],
            [12_000.0, 10_000.0],
            0.3,
        );
        blob(
            &mut random,
            &mut columns,
            4_000,
            [14_000.0, 8_000.0],
            [3_000.0, 2_500.0],
            0.0,
        );
        for _ in 0..1_000 {
            columns[0].push(260_000.0 * random.uniform());
            columns[1].push(260_000.0 * random.uniform());
        }
        columns
    }

    #[test]
    fn cells_are_outlined_without_the_debris() {
        let columns = cells_and_debris();
        let scales = linear();
        let found = run(&AutoStep::cells(0, 1), &scales, &columns).unwrap();
        assert_eq!(found.name, "Cells");
        assert_eq!(found.fit.placement, Placement::Outline);
        assert_eq!(found.fit.clusters, 2);
        assert_eq!(found.fit.parent_events, 25_000);
        let cells = inside(&found.gate, &scales, &columns, 0, 20_000);
        let debris = inside(&found.gate, &scales, &columns, 20_000, 24_000);
        assert!(cells > 18_500, "{cells} of 20,000 cells");
        assert!(debris < 40, "{debris} of 4,000 debris events");
        let Shape::Polygon { vertices, .. } = &found.gate.shape else {
            panic!("an automatic gate is a polygon");
        };
        assert!(vertices.len() >= 4 && vertices.len() <= MAX_VERTICES);
        assert_eq!(
            found.fit.inside_events as usize,
            inside(&found.gate, &scales, &columns, 0, 25_000)
        );
    }

    /// A well as an instrument with a wide range records it, on a linear axis
    /// that reaches far past the cells: scatter that spreads evenly on a
    /// logarithmic axis, debris first, then the cells.
    fn wide_well(random: &mut Random, debris: usize, cells: usize, at: f64) -> [Vec<f64>; 2] {
        let mut columns = [Vec::new(), Vec::new()];
        for (count, middle, spread) in [(debris, 5.9, 0.10), (cells, at, 0.20)] {
            for _ in 0..count {
                let along = spread * random.normal();
                columns[0].push(10f64.powf(middle + along));
                columns[1].push(10f64.powf(middle - 0.1 + along + 0.08 * random.normal()));
            }
        }
        columns
    }

    fn wide() -> Scales {
        Scales::new()
            .with(0, Scale::linear(-1e7, 1.15e8).unwrap())
            .with(1, Scale::linear(-1.2e7, 3.6e7).unwrap())
    }

    fn each_of(wells: &[[Vec<f64>; 2]], steps: &[AutoStep], scales: &Scales) -> Vec<Vec<AutoGate>> {
        each_by_kind(wells, steps, scales, &[])
    }

    fn each_by_kind(
        wells: &[[Vec<f64>; 2]],
        steps: &[AutoStep],
        scales: &Scales,
        kinds: &[Option<usize>],
    ) -> Vec<Vec<AutoGate>> {
        let mut sources: Vec<Columns> = wells.iter().map(|w| Columns::new(w.to_vec()).unwrap()).collect();
        let mut samples: Vec<AutoSample<'_, Columns>> = sources
            .iter_mut()
            .map(|source| AutoSample {
                scales,
                source,
                parent: None,
            })
            .collect();
        auto_gate_kinds(steps, &mut samples, kinds, OWN_FIT_EVENTS).unwrap()
    }

    #[test]
    fn debris_denser_than_the_cells_is_left_out() {
        let mut random = Random(0xDEB);
        let scales = wide();
        let columns = wide_well(&mut random, 3_000, 7_000, 7.0);
        // The densest cluster of the plot as it is drawn is the debris.
        let densest = AutoStep::new("Densest", 0, 1, AutoMethod::cluster(0.07));
        let found = run(&densest, &scales, &columns).unwrap();
        assert!(inside(&found.gate, &scales, &columns, 0, 3_000) > 2_500);
        assert!(inside(&found.gate, &scales, &columns, 3_000, 10_000) < 1_500);

        let found = run(&AutoStep::cells(0, 1), &scales, &columns).unwrap();
        assert_eq!(found.fit.clusters, 2);
        let debris = inside(&found.gate, &scales, &columns, 0, 3_000);
        let cells = inside(&found.gate, &scales, &columns, 3_000, 10_000);
        assert!(debris < 90, "{debris} of 3,000 debris events");
        assert!(cells > 4_500, "{cells} of 7,000 cells");
    }

    /// Groups of events along the diagonal of the scatter plot: how many, the
    /// logarithm of their forward and of their side scatter, and its spread.
    fn scatter_groups(random: &mut Random, groups: &[(usize, [f64; 2], f64)]) -> [Vec<f64>; 2] {
        let mut columns = [Vec::new(), Vec::new()];
        for &(count, [forward, side], spread) in groups {
            for _ in 0..count {
                let along = spread * random.normal();
                columns[0].push(10f64.powf(forward + along));
                columns[1].push(10f64.powf(side + along + 0.08 * random.normal()));
            }
        }
        columns
    }

    #[test]
    fn debris_grown_together_with_the_cells_is_left_out_as_in_the_other_samples() {
        let mut random = Random(0x9A17);
        let scales = wide();
        let (debris, cells) = ((2_500, [6.2, 6.1], 0.16), (6_000, [6.9, 6.8], 0.18));
        let mut wells: Vec<_> = (0..6)
            .map(|_| scatter_groups(&mut random, &[debris, cells]))
            .collect();
        // Here events of every size between the two leave no gap.
        wells.push(scatter_groups(
            &mut random,
            &[debris, cells, (2_500, [6.55, 6.45], 0.15)],
        ));
        let step = [AutoStep::cells(0, 1)];
        let alone = &each_of(&wells[6..], &step, &scales)[0][0];
        assert_eq!(alone.fit.clusters, 1);
        assert!(inside(&alone.gate, &scales, &wells[6], 0, 2_500) > 2_000);

        let each = each_of(&wells, &step, &scales);
        for (gates, well) in each.iter().zip(&wells) {
            let debris = inside(&gates[0].gate, &scales, well, 0, 2_500);
            let cells = inside(&gates[0].gate, &scales, well, 2_500, 8_500);
            assert!(debris < 250, "{debris} of 2,500 debris events");
            assert!(cells > 5_000, "{cells} of 6,000 cells");
            assert_eq!(gates[0].fit.check, None);
        }
    }

    #[test]
    fn dead_cells_with_the_side_scatter_of_live_ones_are_no_debris() {
        let mut random = Random(0xDEAD);
        let scales = wide();
        let groups = [(2_500, [6.5, 6.8], 0.11), (5_000, [6.92, 6.85], 0.11)];
        let well = scatter_groups(&mut random, &groups);
        let found = run(&AutoStep::cells(0, 1), &scales, &well).unwrap();
        assert_eq!(found.fit.clusters, 2);
        let dead = inside(&found.gate, &scales, &well, 0, 2_500);
        assert!(dead > 1_800, "{dead} of 2,500 dead cells");
    }

    /// Single cells of this area on area against width, and a tail of
    /// doublets with no gap before it.
    fn with_doublets(random: &mut Random, singles: usize, area: f64) -> [Vec<f64>; 2] {
        let mut well = [Vec::new(), Vec::new()];
        let spread = [0.25 * area, 9_000.0];
        blob(random, &mut well, singles, [area, 80_000.0], spread, 0.0);
        for _ in 0..singles / 2 {
            let times = 1.0 + 1.3 * random.uniform();
            let middle = [times * area, (0.5 + 0.5 * times) * 80_000.0];
            blob(random, &mut well, 1, middle, spread, 0.0);
        }
        well
    }

    #[test]
    fn a_tail_of_doublets_is_left_out_of_the_single_cells() {
        let mut random = Random(0xD0B1);
        let scales = linear();
        let area = 60_000.0;
        let well = with_doublets(&mut random, 10_000, area);
        let step = AutoStep::single_cells(0, 1, Pulse::Width);
        let found = run(&step, &scales, &well).unwrap();
        let method = AutoMethod::single_cells(Tightness::Usual, None);
        let whole = run(&AutoStep::new("All", 0, 1, method), &scales, &well).unwrap();
        // The far end of the tail: clearly two cells.
        let kept = |gate: &AutoGate| {
            let prepared = gate.gate.prepare(&scales).unwrap();
            let far = |i: &usize| well[0][*i] > 1.7 * area && well[1][*i] > 115_000.0;
            let far: Vec<usize> = (0..well[0].len()).filter(far).collect();
            let kept = far.iter().filter(|&&i| prepared.contains(well[0][i], well[1][i]));
            100 * kept.count() / far.len()
        };
        assert!(kept(&whole) > 80, "{}", kept(&whole));
        assert!(kept(&found) < 25, "{}", kept(&found));
        let singles = inside(&found.gate, &scales, &well, 0, 10_000);
        assert!(singles > 9_600, "{singles}");
        assert!(found.fit.doublets.is_some() && whole.fit.doublets.is_none());
    }

    #[test]
    fn large_cells_on_a_plate_of_small_ones_have_single_cells_of_their_own() {
        let mut random = Random(0xD0B2);
        // The large cells lie where the doublets of the small ones do.
        let mut wells: Vec<_> = (0..5)
            .map(|_| with_doublets(&mut random, 4_000, 40_000.0))
            .collect();
        let mut large = [Vec::new(), Vec::new()];
        blob(
            &mut random,
            &mut large,
            600,
            [86_000.0, 128_000.0],
            [18_000.0, 9_000.0],
            0.0,
        );
        wells.push(large);
        let steps = [AutoStep::single_cells(0, 1, Pulse::Width)];
        let each = each_of(&wells, &steps, &linear());
        let fit = &each[5][0].fit;
        assert!(!fit.pooled);
        assert!(fit.inside_events > 560, "{}", fit.inside_events);
    }

    /// Small cells in a tight group, with doublets in one of their own where
    /// the single cells of larger ones lie.
    fn small_cells(random: &mut Random, singles: usize, doublets: usize) -> [Vec<f64>; 2] {
        let mut well = [Vec::new(), Vec::new()];
        blob(
            random,
            &mut well,
            singles,
            [22_000.0, 40_000.0],
            [3_000.0, 4_000.0],
            0.0,
        );
        blob(
            random,
            &mut well,
            doublets,
            [44_000.0, 76_000.0],
            [4_000.0, 5_000.0],
            0.0,
        );
        well
    }

    #[test]
    fn small_cells_on_a_plate_of_large_ones_keep_their_singles_not_their_doublets() {
        let mut random = Random(0xD0B3);
        let scales = linear();
        let mut wells: Vec<_> = (0..8)
            .map(|_| with_doublets(&mut random, 4_000, 50_000.0))
            .collect();
        wells.push(small_cells(&mut random, 1_600, 400));
        // Too few for a gate of its own.
        wells.push(small_cells(&mut random, 160, 40));
        let steps = [AutoStep::single_cells(0, 1, Pulse::Width)];
        let gates = |kinds: &[Option<usize>]| -> Vec<AutoGate> {
            let each = each_by_kind(&wells, &steps, &scales, kinds);
            each.into_iter().map(|mut gates| gates.remove(0)).collect()
        };
        let share = |gates: &[AutoGate], well: usize, from: usize, to: usize| {
            100 * inside(&gates[well].gate, &scales, &wells[well], from, to) / (to - from)
        };
        let plate = gates(&[]);
        assert!(plate[..8].iter().all(|gate| !gate.fit.apart && !gate.fit.pooled));
        let fit = &plate[8].fit;
        assert!(fit.apart && !fit.pooled && fit.check.is_none(), "{fit:?}");
        assert!(share(&plate, 8, 0, 1_600) > 90, "{}", share(&plate, 8, 0, 1_600));
        assert!(
            share(&plate, 8, 1_600, 2_000) < 10,
            "{}",
            share(&plate, 8, 1_600, 2_000)
        );
        // With nothing to say which cells it holds, the small well gets the
        // gate of the plate, which is marked for how little it keeps.
        let fit = &plate[9].fit;
        assert!(fit.pooled && !fit.of_kind, "{fit:?}");
        assert!(matches!(fit.check, Some(Check::KeepsLess { .. })), "{fit:?}");

        let kinds: Vec<Option<usize>> = (0..10).map(|well| Some(usize::from(well >= 8))).collect();
        let by_kind = gates(&kinds);
        assert_eq!(by_kind[..9], plate[..9]);
        let fit = &by_kind[9].fit;
        assert!(fit.pooled && fit.of_kind && fit.check.is_none(), "{fit:?}");
        assert!(share(&by_kind, 9, 0, 160) > 90, "{}", share(&by_kind, 9, 0, 160));
        assert!(
            share(&by_kind, 9, 160, 200) < 10,
            "{}",
            share(&by_kind, 9, 160, 200)
        );
    }

    #[test]
    fn a_well_with_no_clear_cluster_is_marked_for_the_gate_it_borrows() {
        let mut random = Random(0xD0B4);
        let mut wells: Vec<_> = (0..5)
            .map(|_| with_doublets(&mut random, 4_000, 50_000.0))
            .collect();
        // Three like groups, none where the others have their cells.
        let mut odd = [Vec::new(), Vec::new()];
        for middle in [
            [160_000.0, 60_000.0],
            [200_000.0, 180_000.0],
            [30_000.0, 200_000.0],
        ] {
            blob(&mut random, &mut odd, 300, middle, [6_000.0, 6_000.0], 0.0);
        }
        wells.push(odd);
        let steps = [AutoStep::single_cells(0, 1, Pulse::Width)];
        let each = each_of(&wells, &steps, &linear());
        assert!(each[5][0].fit.pooled);
        assert_eq!(each[5][0].fit.check, Some(Check::NoneOfItsOwn));
        assert!(each[..5].iter().all(|gates| gates[0].fit.check.is_none()));
    }

    #[test]
    fn a_well_that_does_not_fit_its_plate_is_marked() {
        let mut random = Random(0xF1A6);
        let scales = wide();
        let mut wells: Vec<[Vec<f64>; 2]> = (0..8).map(|_| wide_well(&mut random, 600, 5_000, 6.9)).collect();
        // Mostly debris, nothing but debris, and cells of another size.
        wells.push(wide_well(&mut random, 4_000, 1_000, 6.9));
        wells.push(wide_well(&mut random, 4_000, 0, 6.9));
        wells.push(wide_well(&mut random, 0, 5_000, 7.3));
        let checks: Vec<Option<Check>> = each_of(&wells, &[AutoStep::cells(0, 1)], &scales)
            .iter()
            .map(|gates| gates[0].fit.check)
            .collect();
        assert_eq!(checks[..8], [None; 8]);
        assert!(matches!(checks[8], Some(Check::KeepsLess { .. })), "{checks:?}");
        assert_eq!(checks[9], Some(Check::OnDebris));
        assert_eq!(checks[10], Some(Check::Elsewhere));

        // Two wells alone say nothing about each other.
        let two = each_of(&wells[7..9], &[AutoStep::cells(0, 1)], &scales);
        assert!(two.iter().all(|gates| gates[0].fit.check.is_none()));
    }

    use crate::gate::Shape;

    #[test]
    fn a_seed_picks_the_cluster_to_outline() {
        let columns = cells_and_debris();
        let scales = linear();
        let step = AutoStep::new("Debris", 0, 1, AutoMethod::cluster_at([15_000.0, 9_000.0], 0.07));
        let found = run(&step, &scales, &columns).unwrap();
        let cells = inside(&found.gate, &scales, &columns, 0, 20_000);
        let debris = inside(&found.gate, &scales, &columns, 20_000, 24_000);
        assert!(cells < 20, "{cells} cells in the debris gate");
        assert!(debris > 3_600, "{debris} of 4,000 debris events");
    }

    #[test]
    fn a_wider_level_makes_a_wider_gate() {
        let columns = cells_and_debris();
        let scales = linear();
        let count = |level| {
            run(
                &AutoStep::new("c", 0, 1, AutoMethod::cluster(level)),
                &scales,
                &columns,
            )
            .unwrap()
            .fit
            .inside_events
        };
        let (wide, default, tight) = (count(0.02), count(0.07), count(0.4));
        assert!(wide > default && default > tight, "{wide} {default} {tight}");
    }

    #[test]
    fn a_tight_plate_keeps_fewer_cells_than_a_loose_one() {
        let columns = cells_and_debris();
        let scales = linear();
        for method in [AutoMethod::cells, |tightness| {
            AutoMethod::single_cells(tightness, None)
        }] {
            let [loose, usual, tight] =
                [Tightness::Loose, Tightness::Usual, Tightness::Tight].map(|tightness| {
                    let step = AutoStep::new("c", 0, 1, method(tightness));
                    run(&step, &scales, &columns).unwrap().fit.inside_events
                });
            assert!(loose > usual && usual > tight, "{loose} {usual} {tight}");
        }
    }

    /// 15,000 dim events and `dead` bright ones, both tilted the same way.
    fn live_and_dead(dead: usize) -> [Vec<f64>; 2] {
        let mut random = Random(0xD1CE);
        let mut columns = [Vec::new(), Vec::new()];
        blob(
            &mut random,
            &mut columns,
            15_000,
            [70_000.0, 110_000.0],
            [7_000.0, 25_000.0],
            0.25,
        );
        blob(
            &mut random,
            &mut columns,
            dead,
            [160_000.0, 100_000.0],
            [10_000.0, 25_000.0],
            0.25,
        );
        columns
    }

    #[test]
    fn a_split_follows_the_valley_between_two_clusters() {
        let columns = live_and_dead(5_000);
        let scales = linear();
        let live = run(
            &AutoStep::new("Live", 0, 1, AutoMethod::split(Side::Low)),
            &scales,
            &columns,
        )
        .unwrap();
        assert_eq!(live.fit.placement, Placement::Valley);
        assert_eq!(live.fit.clusters, 2);
        let kept = inside(&live.gate, &scales, &columns, 0, 15_000);
        let wrong = inside(&live.gate, &scales, &columns, 15_000, 20_000);
        assert!(kept > 14_950, "{kept} of 15,000 dim events");
        assert!(wrong < 50, "{wrong} of 5,000 bright events");

        let dead = run(
            &AutoStep::new("Dead", 0, 1, AutoMethod::split(Side::High)),
            &scales,
            &columns,
        )
        .unwrap();
        assert_eq!(dead.fit.placement, Placement::Valley);
        assert_eq!(live.fit.inside_events + dead.fit.inside_events, 20_000);
    }

    #[test]
    fn a_split_beside_one_cluster_keeps_nearly_all_of_it() {
        let columns = live_and_dead(0);
        let scales = linear();
        let live = run(
            &AutoStep::new("Live", 0, 1, AutoMethod::split(Side::Low)),
            &scales,
            &columns,
        )
        .unwrap();
        assert_eq!(live.fit.placement, Placement::Spread);
        assert_eq!(live.fit.clusters, 1);
        assert!(
            live.fit.inside_events > 14_900,
            "{} of 15,000",
            live.fit.inside_events
        );
        // A few bright events are not a cluster, and stay out.
        let mut columns = columns;
        let mut random = Random(7);
        blob(
            &mut random,
            &mut columns,
            150,
            [170_000.0, 100_000.0],
            [8_000.0, 25_000.0],
            0.25,
        );
        let live = run(
            &AutoStep::new("Live", 0, 1, AutoMethod::split(Side::Low)),
            &scales,
            &columns,
        )
        .unwrap();
        assert_eq!(live.fit.placement, Placement::Spread);
        let wrong = inside(&live.gate, &scales, &columns, 15_000, 15_150);
        assert!(wrong < 8, "{wrong} of 150 bright events");
    }

    #[test]
    fn a_split_through_events_is_marked_and_one_in_a_gap_is_not() {
        let step = AutoStep::new("Live", 0, 1, AutoMethod::split(Side::Low));
        let scales = linear();
        let gap = run(&step, &scales, &live_and_dead(3_000)).unwrap();
        assert_eq!((gap.fit.placement, gap.fit.check), (Placement::Valley, None));
        let lone = run(&step, &scales, &live_and_dead(0)).unwrap();
        assert_eq!((lone.fit.placement, lone.fit.check), (Placement::Spread, None));
        // Nothing but a flat smear: the line has no gap to run through.
        let mut random = Random(0x57EA);
        let mut smear = [Vec::new(), Vec::new()];
        for _ in 0..5_000 {
            smear[0].push(50_000.0 + 40_000.0 * random.uniform());
            smear[1].push(80_000.0 + 10_000.0 * random.normal());
        }
        let found = AutoStep::new(
            "Live",
            0,
            1,
            AutoMethod::Split {
                keep: Side::Low,
                spread: 0.5,
            },
        );
        let found = run(&found, &scales, &smear).unwrap();
        assert!(
            matches!(found.fit.check, Some(Check::Edge { percent: 10.. })),
            "{:?}",
            found.fit
        );
    }

    /// Cells on a scatter area and a dye they take up in proportion to it:
    /// this much per unit of scatter, spread by `spread` of a unit.
    fn dyed(random: &mut Random, cells: usize, dye: f64, spread: f64) -> [Vec<f64>; 2] {
        let mut columns = [Vec::new(), Vec::new()];
        for _ in 0..cells {
            let size = 5.0e6 * (0.45 * random.normal()).exp();
            columns[0].push(size * (dye + spread * random.normal()));
            columns[1].push(size);
        }
        columns
    }

    /// `live` cells around zero and `dead` ones with much dye.
    fn dyed_well(random: &mut Random, live: usize, dead: usize) -> [Vec<f64>; 2] {
        let mut well = dyed(random, live, 0.0002, 0.001);
        for (all, more) in well.iter_mut().zip(dyed(random, dead, 0.03, 0.006)) {
            all.extend(more);
        }
        well
    }

    /// An axis that shows cells around zero as two clusters, and scatter.
    fn dye_axes() -> Scales {
        let dye = Scale::biex(BiexSettings {
            pos: 5.0,
            neg: 0.0,
            width_basis: -100.0,
            max_range: 9_999_999.999_999_998,
        });
        Scales::new()
            .with(0, dye.unwrap())
            .with(1, Scale::linear(-2.0e6, 3.0e7).unwrap())
    }

    #[test]
    fn live_cells_around_zero_are_not_cut_in_two() {
        let mut random = Random(0x11FE);
        let well = dyed_well(&mut random, 6_000, 1_500);
        let live = run(&AutoStep::live(0, 1), &dye_axes(), &well).unwrap();
        assert_eq!((live.fit.placement, live.fit.check), (Placement::Valley, None));
        let kept = inside(&live.gate, &dye_axes(), &well, 0, 6_000);
        let wrong = inside(&live.gate, &dye_axes(), &well, 6_000, 7_500);
        assert!(kept > 5_900, "{kept} of 6,000 live cells");
        assert!(wrong < 30, "{wrong} of 1,500 dead cells");
    }

    #[test]
    fn a_large_live_cell_with_the_dye_of_a_small_dead_one_is_kept() {
        // Per unit of scatter dead cells shine three times as much, but the
        // cells differ more than that in size.
        let mut random = Random(0x51DE);
        let mut well = dyed(&mut random, 6_000, 0.010, 0.0012);
        for (all, more) in well.iter_mut().zip(dyed(&mut random, 2_000, 0.028, 0.003)) {
            all.extend(more);
        }
        let live = run(&AutoStep::live(0, 1), &dye_axes(), &well).unwrap();
        let kept = inside(&live.gate, &dye_axes(), &well, 0, 6_000);
        let wrong = inside(&live.gate, &dye_axes(), &well, 6_000, 8_000);
        assert!(kept > 5_850, "{kept} of 6,000 live cells");
        assert!(wrong < 60, "{wrong} of 2,000 dead cells");
    }

    #[test]
    fn a_well_with_one_group_of_cells_follows_its_plate() {
        let mut random = Random(0x9A7E);
        let mut wells: Vec<[Vec<f64>; 2]> = (0..6).map(|_| dyed_well(&mut random, 3_000, 800)).collect();
        wells.push(dyed_well(&mut random, 3_000, 0));
        wells.push(dyed_well(&mut random, 0, 3_000));
        wells.push(dyed_well(&mut random, 600, 2_400));
        let series = each_of(&wells, &[AutoStep::live(0, 1)], &dye_axes());
        let fits: Vec<AutoFit> = series.iter().map(|gates| gates[0].fit).collect();
        for fit in &fits[..6] {
            assert_eq!((fit.placement, fit.check), (Placement::Valley, None), "{fit:?}");
        }
        // Only live cells: nearly all are kept, and nothing is doubtful.
        assert_eq!((fits[6].placement, fits[6].check), (Placement::Shared, None));
        assert!(fits[6].inside_events > 2_970, "{:?}", fits[6]);
        // Only dead ones: none are kept, and the gate is marked.
        assert_eq!(
            (fits[7].placement, fits[7].check),
            (Placement::Shared, Some(Check::MostlyDyed))
        );
        assert!(fits[7].inside_events < 30, "{:?}", fits[7]);
        assert_eq!(fits[8].check, Some(Check::MostlyDyed));
        assert!(fits[8].inside_events.abs_diff(600) < 20, "{:?}", fits[8]);
    }

    #[test]
    fn one_group_away_from_zero_is_marked_until_other_samples_place_the_line() {
        let mut random = Random(0x10E6);
        let wells: Vec<[Vec<f64>; 2]> = (0..4).map(|_| dyed_well(&mut random, 0, 3_000)).collect();
        for gates in each_of(&wells, &[AutoStep::live(0, 1)], &dye_axes()) {
            let fit = gates[0].fit;
            assert_eq!(
                (fit.placement, fit.check),
                (Placement::Spread, Some(Check::OneGroup))
            );
            assert!(fit.inside_events > 2_900, "{fit:?}");
        }
        let known = AutoStep {
            gap: Some(0.012),
            ..AutoStep::live(0, 1)
        };
        for gates in each_of(&wells, &[known], &dye_axes()) {
            let fit = gates[0].fit;
            assert_eq!(
                (fit.placement, fit.check),
                (Placement::Shared, Some(Check::MostlyDyed))
            );
            assert!(fit.inside_events < 30, "{fit:?}");
            assert_eq!(fit.line.unwrap().usual, Some(0.012));
        }
        // Around zero there is no dye, and nothing to ask.
        let wells: Vec<[Vec<f64>; 2]> = (0..4).map(|_| dyed_well(&mut random, 3_000, 0)).collect();
        for gates in each_of(&wells, &[AutoStep::live(0, 1)], &dye_axes()) {
            assert_eq!(gates[0].fit.check, None, "{:?}", gates[0].fit);
        }
    }

    /// The live gates of wells that hold these kinds of cells.
    fn live_by_kind(wells: &[[Vec<f64>; 2]], kinds: &[Option<usize>]) -> Vec<AutoFit> {
        let series = each_by_kind(wells, &[AutoStep::live(0, 1)], &dye_axes(), kinds);
        series.iter().map(|gates| gates[0].fit).collect()
    }

    /// Cells with these amounts of dye per scatter, each with its spread.
    fn mixed(random: &mut Random, groups: &[(usize, f64, f64)]) -> [Vec<f64>; 2] {
        let mut well = [Vec::new(), Vec::new()];
        for &(cells, dye, spread) in groups {
            for (all, more) in well.iter_mut().zip(dyed(random, cells, dye, spread)) {
                all.extend(more);
            }
        }
        well
    }

    #[test]
    fn each_kind_of_cells_has_a_line_of_its_own() {
        // The dead cells of the second kind take up less dye than the live
        // ones of the first, so no one line parts both.
        let mut random = Random(0x11E5);
        let mut wells: Vec<[Vec<f64>; 2]> = Vec::new();
        for _ in 0..6 {
            wells.push(mixed(&mut random, &[(2_000, 0.02, 0.003), (1_000, 0.2, 0.03)]));
        }
        for _ in 0..4 {
            wells.push(mixed(
                &mut random,
                &[(1_800, 0.0005, 0.0003), (1_200, 0.01, 0.0015)],
            ));
        }
        // One of them has too few dead cells to show a gap, one too few events.
        wells.push(mixed(&mut random, &[(3_000, 0.0005, 0.0003)]));
        wells.push(mixed(&mut random, &[(200, 0.0005, 0.0003), (200, 0.01, 0.0015)]));
        wells.push(mixed(&mut random, &[(3_000, 0.0035, 0.001)]));
        let kinds: Vec<Option<usize>> = (0..13).map(|at| Some(usize::from(at >= 6))).collect();

        let one_line = live_by_kind(&wells, &[]);
        assert!(one_line.iter().all(|fit| !fit.line.unwrap().of_kind));
        // A small well borrows a line that keeps its dead cells.
        assert!(one_line[11].inside_events > 390, "{:?}", one_line[11]);
        assert_eq!(one_line[6].check, Some(Check::Unlike));

        let fits = live_by_kind(&wells, &kinds);
        assert!(fits.iter().all(|fit| fit.line.unwrap().of_kind));
        assert!(fits[..12].iter().all(|fit| fit.check.is_none()));
        for fit in &fits[..6] {
            assert!(fit.inside_events.abs_diff(2_000) < 30, "{fit:?}");
        }
        for fit in &fits[6..10] {
            assert!(fit.inside_events.abs_diff(1_800) < 30, "{fit:?}");
        }
        assert!(fits[10].inside_events > 2_950, "{:?}", fits[10]);
        // Where its live and dead cells run together, a well takes the line
        // of its kind too, and is marked.
        assert_eq!(fits[12].check, Some(Check::Between));
        let line = fits[12].line.unwrap();
        assert_eq!(Some(line.ratio), line.usual);
        assert!(
            fits[11].pooled && fits[11].inside_events.abs_diff(200) < 10,
            "{:?}",
            fits[11]
        );
        // The usual gap of a well is that of its kind.
        assert!(fits[0].line.unwrap().usual > fits[6].line.unwrap().usual);
        assert_eq!(fits[6].line.unwrap().usual, fits[11].line.unwrap().usual);
    }

    /// The dye in one of 32 wells of one group each, a little more in each.
    fn dye_in(well: usize) -> f64 {
        0.0035 * 1.075_f64.powi(i32::try_from(well).unwrap())
    }

    /// Wells of kinds of cells whose groups run into each other, so that the
    /// plate as a whole shows no gap: three wells of kind 0, which hold these
    /// groups, then four each of eight kinds with one group.
    fn smeared(random: &mut Random, first: &[(usize, f64, f64)]) -> (Vec<[Vec<f64>; 2]>, Vec<Option<usize>>) {
        let mut wells: Vec<[Vec<f64>; 2]> = (0..3).map(|_| mixed(random, first)).collect();
        let mut kinds = vec![Some(0); 3];
        for well in 0..32 {
            wells.push(mixed(random, &[(2_000, dye_in(well), 0.2 * dye_in(well))]));
            kinds.push(Some(1 + well / 4));
        }
        (wells, kinds)
    }

    #[test]
    fn the_gap_of_one_kind_places_the_line_of_the_others() {
        let mut random = Random(0x1E7D);
        let (wells, kinds) = smeared(&mut random, &[(600, 0.003, 0.0006), (1_400, 0.030, 0.006)]);
        for (kinds, kind) in [(&kinds[..], Some(0)), (&[][..], None)] {
            let fits = live_by_kind(&wells, kinds);
            for fit in &fits[..3] {
                assert!(fit.inside_events.abs_diff(600) < 40, "{fit:?}");
            }
            for fit in &fits[3..] {
                let few = FewSamples { samples: 3, kind };
                assert_eq!(fit.line.unwrap().few, Some(few), "{fit:?}");
                assert_ne!(fit.check, Some(Check::OneGroup));
            }
            // Live cells below the gap are kept, dyed ones above it are not.
            let gap = fits[3].line.unwrap().usual.unwrap();
            assert!((0.006..0.02).contains(&gap), "{gap}");
            for (well, fit) in fits[3..].iter().enumerate() {
                let dye = dye_in(well) / gap;
                assert!(dye > 0.6 || fit.inside_events > 1_900, "{fit:?}");
                assert!(dye < 1.7 || fit.inside_events < 100, "{fit:?}");
            }
        }
    }

    #[test]
    fn a_few_brighter_cells_of_one_kind_place_no_line_for_the_others() {
        // The gap lies above cells that may all be dyed.
        let mut random = Random(0x0B17);
        let (wells, kinds) = smeared(&mut random, &[(2_700, 0.03, 0.005), (300, 0.4, 0.05)]);
        for kinds in [&kinds[..], &[]] {
            for fit in &live_by_kind(&wells, kinds)[3..] {
                assert_eq!(fit.line.unwrap().few, None);
                assert_eq!(fit.check, Some(Check::OneGroup), "{fit:?}");
            }
        }
    }

    #[test]
    fn a_kind_at_the_gap_of_another_is_taken_for_one_thing_in_all_wells() {
        // Live cells at the gap, in one well above it, with some dyed ones.
        let mut random = Random(0x51DE5);
        let first = [(600, 0.003, 0.0006), (1_400, 0.030, 0.006)];
        let (mut wells, mut kinds) = smeared(&mut random, &first);
        for at in 0..5 {
            let dye = 0.0070 + 0.0005 * f64::from(at);
            wells.push(mixed(
                &mut random,
                &[(1_600, dye, 0.2 * dye), (600, 0.013, 0.0035)],
            ));
            kinds.push(Some(20));
        }
        for fit in &live_by_kind(&wells, &kinds)[35..] {
            assert!(fit.line.unwrap().few.is_some(), "{fit:?}");
            assert!(fit.inside_events > 1_650, "{fit:?}");
        }
    }

    #[test]
    fn a_kind_in_one_dyed_group_does_not_turn_live() {
        let mut random = Random(0x0D1E);
        let mut wells: Vec<[Vec<f64>; 2]> = (0..6).map(|_| dyed_well(&mut random, 3_000, 800)).collect();
        // One dyed group, alone and with some brighter cells that make a gap.
        for _ in 0..4 {
            wells.push(mixed(&mut random, &[(3_000, 0.03, 0.005)]));
        }
        for _ in 0..4 {
            wells.push(mixed(&mut random, &[(2_700, 0.03, 0.005), (300, 0.4, 0.05)]));
        }
        // The same with a few cells without dye: in some wells enough for a
        // gap, in the kind as a whole too few for a group of live cells.
        for live in [100, 100, 100, 0, 0, 0] {
            wells.push(mixed(&mut random, &[(3_000, 0.03, 0.005), (live, 0.0002, 0.001)]));
        }
        let kinds: Vec<Option<usize>> = (0..20)
            .map(|at| match at {
                0..6 => None,
                6..10 => Some(7),
                10..14 => Some(3),
                _ => Some(1),
            })
            .collect();
        let as_before = live_by_kind(&wells, &[]);
        let fits = live_by_kind(&wells, &kinds);
        assert_eq!(fits, as_before);
        for fit in &fits[6..10] {
            assert!(fit.inside_events < 30, "{fit:?}");
            assert_eq!(fit.check, Some(Check::MostlyDyed));
        }
        // A well follows a clear gap of its own, and is marked for it.
        assert!(fits[10..14].iter().all(|fit| fit.check == Some(Check::Unlike)));
        for fit in &fits[14..] {
            assert!(fit.inside_events < 130, "{fit:?}");
            assert_eq!(fit.check, Some(Check::MostlyDyed));
        }
    }

    #[test]
    fn the_size_of_dyed_cells_says_whether_they_look_dead() {
        // Mostly dyed wells: the forward scatter of the live and the dyed
        // cells, per unit of side scatter, and how many are live.
        let marks_of = |live: f64, dyed: f64, kept: usize, step: AutoStep| {
            let mut random = Random(0x0DEAD);
            let mut wells: Vec<[Vec<f64>; 2]> = (0..6).map(|_| dyed_well(&mut random, 3_000, 800)).collect();
            wells.push(dyed_well(&mut random, kept, 3_000 - kept));
            let mut sources: Vec<Columns> = wells
                .into_iter()
                .map(|[dye, side]| {
                    let part = if side.len() == 3_000 { kept } else { 3_000 };
                    let forward = side
                        .iter()
                        .enumerate()
                        .map(|(event, side)| side * if event < part { live } else { dyed })
                        .collect();
                    Columns::new(vec![dye, side, forward]).unwrap()
                })
                .collect();
            let scales = dye_axes();
            let mut samples: Vec<AutoSample<'_, Columns>> = sources
                .iter_mut()
                .map(|source| AutoSample {
                    scales: &scales,
                    source,
                    parent: None,
                })
                .collect();
            let series = auto_gate_each(&[step], &mut samples, OWN_FIT_EVENTS).unwrap();
            // Wells that keep most of their cells are never marked for size.
            assert!(series[..6].iter().all(|gates| gates[0].fit.check.is_none()));
            series[6][0].fit
        };
        let step = || AutoStep::live(0, 1).with_size(2, 1);

        let look_dead = marks_of(1.0, 0.6, 600, step());
        assert!(
            matches!(look_dead.check, Some(Check::DyedLookDead { percent: 57..=63 })),
            "{look_dead:?}"
        );
        // As large as the others: they may be alive.
        let alike = marks_of(1.0, 1.0, 600, step());
        assert_eq!(alike.check, Some(Check::MostlyDyed));
        let small = marks_of(0.2, 1.0, 600, step());
        assert!(
            matches!(small.check, Some(Check::KeepsSmall { percent: 15..=25 })),
            "{small:?}"
        );
        // Too few cells kept to say, and no scatter to say it from.
        assert_eq!(marks_of(1.0, 0.6, 20, step()).check, Some(Check::MostlyDyed));
        let unsized_fit = marks_of(1.0, 0.6, 600, AutoStep::live(0, 1));
        assert_eq!(unsized_fit.check, Some(Check::MostlyDyed));
        // The mark never moves the gate.
        assert_eq!(unsized_fit.inside_events, look_dead.inside_events);
    }

    #[test]
    fn a_plate_without_dead_cells_keeps_its_live_ones() {
        let mut random = Random(0xA11E);
        let wells: Vec<[Vec<f64>; 2]> = (0..6).map(|_| dyed_well(&mut random, 3_000, 0)).collect();
        for gates in each_of(&wells, &[AutoStep::live(0, 1)], &dye_axes()) {
            let fit = gates[0].fit;
            assert_eq!((fit.placement, fit.check), (Placement::Spread, None), "{fit:?}");
            assert!(fit.inside_events > 2_950, "{fit:?}");
        }
    }

    #[test]
    fn one_group_at_the_gap_of_the_plate_is_marked() {
        let mut random = Random(0xBE73);
        let mut wells: Vec<[Vec<f64>; 2]> = (0..6).map(|_| dyed_well(&mut random, 3_000, 800)).collect();
        wells.push(dyed(&mut random, 3_000, 0.008, 0.003));
        let series = each_of(&wells, &[AutoStep::live(0, 1)], &dye_axes());
        assert_eq!(
            series[6][0].fit.check,
            Some(Check::Between),
            "{:?}",
            series[6][0].fit
        );
    }

    #[test]
    fn against_another_dye_the_live_gate_is_one_amount_of_dye() {
        let mut random = Random(0xD7E5);
        let mut well = dyed_well(&mut random, 6_000, 1_500);
        // The second axis holds a stain that says nothing of size.
        well[1] = (0..7_500).map(|_| 20_000.0 * random.normal()).collect();
        let axes = dye_axes();
        let scales = axes.clone().with(1, axes.get(0).unwrap().clone());
        let live = run(&AutoStep::live(0, 1), &scales, &well).unwrap();
        let crate::gate::Shape::Polygon { vertices, .. } = &live.gate.shape else {
            panic!("{:?}", live.gate.shape);
        };
        assert_eq!(vertices.len(), 4);
        assert_eq!(vertices[2][0], vertices[3][0]);
        let kept = inside(&live.gate, &scales, &well, 0, 6_000);
        assert!(kept > 5_800, "{kept} of 6,000 live cells");
    }

    #[test]
    fn a_chain_nests_and_counts_as_the_tree_does() {
        // Parameters: scatter area, side scatter, scatter width, a dye on a biexponential axis.
        let mut random = Random(0xC0FFEE);
        let mut columns: Vec<Vec<f64>> = vec![Vec::new(); 4];
        // What each event is: 0 debris, 1 doublet, 2 dead single cell, 3 live single cell.
        let mut kinds = Vec::new();
        for i in 0..30_000 {
            let kind = match i % 30 {
                0..5 => 0,
                5..8 => 1,
                8..13 => 2,
                _ => 3,
            };
            let spread = if kind == 0 { 0.3 } else { 1.0 };
            let size = if kind == 0 { 12_000.0 } else { 100_000.0 } + 9_000.0 * spread * random.normal();
            columns[0].push(size);
            columns[1].push(0.8 * size + 6_000.0 * spread * random.normal());
            columns[2].push(if kind == 1 { 150_000.0 } else { 80_000.0 } + 5_000.0 * random.normal());
            columns[3].push(if kind == 2 { 60_000.0 } else { 300.0 } * (0.35 * random.normal()).exp());
            kinds.push(kind);
        }
        let biex = Scale::biex(BiexSettings {
            pos: 4.5,
            neg: 0.0,
            width_basis: -100.0,
            max_range: 262_144.0,
        })
        .unwrap();
        let scale = Scale::linear(0.0, 262_144.0).unwrap();
        let scales = Scales::new()
            .with(0, scale.clone())
            .with(1, scale.clone())
            .with(2, scale)
            .with(3, biex);
        let steps = [
            AutoStep::cells(0, 1),
            AutoStep::single_cells(0, 2, Pulse::Width),
            AutoStep::live(3, 1),
        ];

        // Two samples pooled: the halves of the same data.
        let halves: Vec<Vec<Vec<f64>>> = [0..15_000, 15_000..30_000]
            .into_iter()
            .map(|range| columns.iter().map(|c| c[range.clone()].to_vec()).collect())
            .collect();
        let mut sources: Vec<Columns> = halves.iter().map(|h| Columns::new(h.clone()).unwrap()).collect();
        let mut samples: Vec<AutoSample<'_, Columns>> = sources
            .iter_mut()
            .map(|source| AutoSample {
                scales: &scales,
                source,
                parent: None,
            })
            .collect();
        let gates = auto_gate_chain(&steps, &mut samples).unwrap();
        assert_eq!(gates.len(), 3);
        assert_eq!(gates[0].fit.parent_events, 30_000);
        assert_eq!(gates[1].fit.parent_events, gates[0].fit.inside_events);
        assert_eq!(gates[2].fit.parent_events, gates[1].fit.inside_events);
        assert_eq!(gates[2].fit.placement, Placement::Valley);

        // The gating tree counts the same events.
        let mut tree = GatingTree::new();
        let mut parent = None;
        for (i, found) in gates.iter().enumerate() {
            let id = PopulationId(i as u64);
            tree.add_gate(id, &found.name, parent, found.gate.clone())
                .unwrap();
            parent = Some(id);
        }
        let mut whole = Columns::new(columns).unwrap();
        let evaluation = tree.evaluate(&scales, &mut whole).unwrap();
        for (i, found) in gates.iter().enumerate() {
            assert_eq!(
                evaluation.count(PopulationId(i as u64)),
                Some(found.fit.inside_events)
            );
        }

        // Each gate keeps what it is for and leaves out what it is against.
        let share = |gate: u64, kind: i32| {
            let members = evaluation.mask(PopulationId(gate)).unwrap();
            let of_kind = kinds.iter().filter(|k| **k == kind).count();
            members.iter().filter(|&event| kinds[event] == kind).count() as f64 / of_kind as f64
        };
        assert!(
            share(0, 0) < 0.01 && share(0, 3) > 0.9,
            "cells: {} {}",
            share(0, 0),
            share(0, 3)
        );
        assert!(
            share(1, 1) < 0.01 && share(1, 3) > 0.88,
            "single cells: {} {}",
            share(1, 1),
            share(1, 3)
        );
        assert!(
            share(2, 2) < 0.01 && share(2, 3) > 0.87,
            "live: {} {}",
            share(2, 2),
            share(2, 3)
        );

        // A gate inside an evaluated population starts from its members.
        let cells = evaluation.mask(PopulationId(0)).unwrap();
        let mut samples = [AutoSample {
            scales: &scales,
            source: &mut whole,
            parent: Some(cells),
        }];
        let again = auto_gate(&steps[1], &mut samples).unwrap();
        assert_eq!(again.gate, gates[1].gate);
        assert_eq!(again.fit.inside_events, gates[1].fit.inside_events);
        assert!(gates[1].fit.pooled && !again.fit.pooled);
    }

    #[test]
    fn a_contour_passes_through_the_point() {
        let columns = cells_and_debris();
        let scales = linear();
        // The cells are centred on (100,000, 80,000) and about 12,000 wide.
        let mut counts = Vec::new();
        for away in [8_000.0, 20_000.0, 30_000.0] {
            let point = [100_000.0 + away, 80_000.0];
            let step = AutoStep::new("Picked", 0, 1, AutoMethod::contour_through(point));
            let found = run(&step, &scales, &columns).unwrap();
            assert!(found.gate.prepare(&scales).unwrap().contains(point[0], point[1]));
            assert!(!found.gate.prepare(&scales).unwrap().contains(14_000.0, 8_000.0));
            counts.push(found.fit.inside_events);
        }
        assert!(counts[0] < counts[1] && counts[1] < counts[2], "{counts:?}");
        assert!(counts[0] > 2_000 && counts[2] < 21_000, "{counts:?}");
        // On the peak itself the gate is small, not empty.
        let step = AutoStep::new("Picked", 0, 1, AutoMethod::contour_through([103_000.0, 80_000.0]));
        let tight = run(&step, &scales, &columns).unwrap().fit.inside_events;
        assert!(tight > 100 && tight < counts[0], "{tight}");
    }

    #[test]
    fn each_sample_gets_gates_of_its_own_and_a_small_one_shares() {
        let scales = linear();
        let mut random = Random(0xBEEF);
        // Two wells whose cells sit a little apart, a nearly empty well, and a
        // well whose events are somewhere else altogether.
        let mut wells: Vec<[Vec<f64>; 2]> = (0..4).map(|_| [Vec::new(), Vec::new()]).collect();
        blob(
            &mut random,
            &mut wells[0],
            6_000,
            [90_000.0, 70_000.0],
            [9_000.0, 8_000.0],
            0.2,
        );
        blob(
            &mut random,
            &mut wells[1],
            6_000,
            [102_000.0, 80_000.0],
            [9_000.0, 8_000.0],
            0.2,
        );
        blob(
            &mut random,
            &mut wells[2],
            40,
            [90_000.0, 70_000.0],
            [9_000.0, 8_000.0],
            0.2,
        );
        blob(
            &mut random,
            &mut wells[3],
            1_000,
            [200_000.0, 30_000.0],
            [5_000.0, 4_000.0],
            0.0,
        );
        let mut sources: Vec<Columns> = wells.iter().map(|w| Columns::new(w.to_vec()).unwrap()).collect();
        let mut samples: Vec<AutoSample<'_, Columns>> = sources
            .iter_mut()
            .map(|source| AutoSample {
                scales: &scales,
                source,
                parent: None,
            })
            .collect();
        let steps = [AutoStep::cells(0, 1)];
        let each = auto_gate_each(&steps, &mut samples, OWN_FIT_EVENTS).unwrap();
        assert_eq!(each.len(), 4);
        let fits: Vec<AutoFit> = each.iter().map(|gates| gates[0].fit).collect();
        assert_eq!(
            fits.iter().map(|f| f.pooled).collect::<Vec<_>>(),
            [false, false, true, false]
        );
        assert_eq!(
            fits.iter().map(|f| f.parent_events).collect::<Vec<_>>(),
            [6_000, 6_000, 40, 1_000]
        );
        assert!(
            fits[0].inside_events > 5_400 && fits[1].inside_events > 5_400,
            "{fits:?}"
        );
        // Each gate fits its own well better than the other well's gate does.
        assert_ne!(each[0][0].gate, each[1][0].gate);
        assert!(inside(&each[1][0].gate, &scales, &wells[0], 0, 6_000) < 4_500);
        assert!(inside(&each[0][0].gate, &scales, &wells[1], 0, 6_000) < 4_500);
        // The small well gets the gate fitted to all four together. The stray
        // well keeps a gate of its own, marked as unlike the others.
        let together = auto_gate(&steps[0], &mut samples).unwrap();
        assert_eq!(each[2][0].gate, together.gate);
        assert_eq!(together.fit.parent_events, 13_040);
        assert_eq!(
            fits.iter().map(|f| f.check).collect::<Vec<_>>(),
            [None, None, None, Some(Check::Elsewhere)]
        );
        assert!(fits[3].inside_events > 900, "{fits:?}");
    }

    #[test]
    fn what_cannot_be_gated_is_an_error() {
        let scales = linear();
        let few = [vec![10_000.0; 5], vec![20_000.0; 5]];
        assert!(matches!(
            run(&AutoStep::cells(0, 1), &scales, &few),
            Err(GateError::AutoGate(_))
        ));
        assert!(matches!(
            run(&AutoStep::live(0, 1), &scales, &few),
            Err(GateError::AutoGate(_))
        ));
        let columns = cells_and_debris();
        for method in [
            AutoMethod::cluster(0.0),
            AutoMethod::cluster(1.0),
            AutoMethod::cluster(f64::NAN),
            AutoMethod::cluster_at([f64::NAN, 1.0], 0.1),
            AutoMethod::Split {
                keep: Side::Low,
                spread: 0.0,
            },
        ] {
            let step = AutoStep::new("x", 0, 1, method);
            assert!(matches!(
                run(&step, &scales, &columns),
                Err(GateError::AutoGate(_))
            ));
        }
        // A seed where there is nothing.
        let empty = AutoStep::new("x", 0, 1, AutoMethod::cluster_at([250_000.0, 3_000.0], 0.1));
        let lone = [vec![100_000.0; 500], vec![100_000.0; 500]];
        assert!(matches!(run(&empty, &scales, &lone), Err(GateError::AutoGate(_))));
        // A missing scale, no samples, and a parent from another sample.
        assert!(matches!(
            run(&AutoStep::cells(0, 5), &scales, &columns),
            Err(GateError::MissingScale(5))
        ));
        let none: &mut [AutoSample<'_, Columns>] = &mut [];
        assert!(matches!(
            auto_gate(&AutoStep::cells(0, 1), none),
            Err(GateError::AutoGate(_))
        ));
        let mut source = Columns::new(columns.to_vec()).unwrap();
        let other = EventMask::full(10);
        let mut samples = [AutoSample {
            scales: &scales,
            source: &mut source,
            parent: Some(&other),
        }];
        assert!(matches!(
            auto_gate(&AutoStep::cells(0, 1), &mut samples),
            Err(GateError::StaleEvaluation)
        ));
    }

    #[test]
    fn a_cluster_one_cell_wide_is_boxed() {
        let scales = linear();
        let lone = [vec![100_000.0; 500], vec![100_000.0; 500]];
        let found = run(&AutoStep::cells(0, 1), &scales, &lone).unwrap();
        assert_eq!(found.fit.inside_events, 500);
    }

    #[test]
    fn vertices_sit_in_the_middle_of_grid_cells() {
        let columns = cells_and_debris();
        let scales = linear();
        let found = run(&AutoStep::cells(0, 1), &scales, &columns).unwrap();
        let Shape::Polygon { vertices, .. } = &found.gate.shape else {
            panic!("an automatic gate is a polygon");
        };
        for vertex in vertices {
            for value in vertex {
                assert_eq!(value % 1024.0, 0.0, "{value} is not the middle of a cell");
            }
        }
    }
}
