//! LEGENDplex: bead-based multiplex immunoassay analysis.
//!
//! A LEGENDplex kit (BioLegend) mixes two bead sets told apart by size, Beads A (smaller) and
//! Beads B (larger), on forward and side scatter. Inside each set every analyte has its own
//! bead ID (A4, A5, ... B2, B3, ...), told apart by the intensity of an internal dye read on a
//! classification channel (APC on most cytometers). The reporter (PE) on each bead measures
//! how much analyte it captured.
//!
//! The steps, after BioLegend's own data analysis software (its manual, 02-0022-02):
//! 1. [`identify_beads`] gates Beads A and B on scatter, then each bead ID on the
//!    classification channel. FlowGo gates can be used instead; the caller then gives the
//!    reporter values of each gate.
//! 2. [`bead_stat`] takes the median reporter MFI and the bead count of each bead ID.
//! 3. [`analyze`] fits a standard curve per analyte from the standard wells (C1 to C7, a
//!    serial dilution of the top standard; C0 is blank and sets the limit of detection),
//!    5PL by default with an F-test against 4PL, and reads each sample's concentration
//!    from it, times the sample's dilution factor, with flags.
//! 4. [`write_results`] writes the results workbook.
//!
//! Nothing here panics on bad input; problems become flags and [`Issue`]s.

mod analysis;
mod beads;
mod curve;
mod kits;
mod num;
mod report;
mod work;

pub use analysis::{
    Analyte, AnalyteResult, BeadSet, BeadStat, Exclusion, Flag, Issue, LimitWork, Measurements, Results,
    SampleResult, SampleWell, Settings, Setup, StandardPoint, StandardWell, WellResult, analyze,
    standard_concentration,
};
pub use beads::{BeadEvents, BeadGates, Identified, SD_LIMIT, apply_gates, bead_stat, identify_beads};
pub use curve::{
    Curve, FitWork, FittedPoint, LOWEST_MFI, Model, ModelChoice, Nudged, ReadBack, fit_curve, fit_work,
};
pub use kits::{DEFAULT_TOP, KITS, Kit, kit};
pub use num::{Middle, middle};
pub use report::write_results;
pub use work::{AnalyteWork, SampleWork, analyte_work, sample_work};
