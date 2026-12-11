//! qFACS: antibodies bound per cell and antigens per cell from Quantibrite PE beads.
//!
//! A port of Mase's qFACS analysis (github.com/masonberger4/qfacs, `qfacs/calc.py` and
//! `qfacs/analysis.py`). The bead curve turns a well's PE gMFI into PE molecules per cell;
//! the no-antibody background and the F:P ratio turn that into antibodies bound per cell (ABC);
//! each antibody's titration is then fitted two ways, isotype-subtracted one-site and total
//! binding with a non-specific term, and antigens per cell = Bmax × valency.
//!
//! The measurements come from the caller: FlowGo takes the gMFIs and counts from its own gates.
//! Nothing here reads files or panics on bad input; problems become [`Issue`]s and flags.

mod analysis;
mod calc;
mod num;
mod setup;

pub use analysis::{
    CROSS_TOL, DEFAULT_BEAD_R2_MIN, DEFAULT_MIN_EVENTS, DEFAULT_SATURATION_K, FP_ASSUMED, FitRow, ISO_FP,
    ISO_MISSING, Measurements, NO_ISO, NS_SHARE_MAX, Results, Settings, WellResult, WellStat, analyze,
};
pub use calc::{BEAD_LABELS, BeadCurve, FitResult, Model, fit_beads, ns_fit, one_site_fit};
pub use setup::{
    BeadRun, CellLine, Experiment, Issue, LayoutLine, Level, NCOLS, Plate, ROWS, Reagent, Role, Setup, Well,
    expand_wells, isotype_mismatch, validate, well_name,
};
