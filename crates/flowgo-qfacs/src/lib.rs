//! qFACS: antibodies bound per cell and antigens per cell from Quantibrite PE beads.
//!
//! A port of Mase's qFACS analysis (github.com/masonberger4/qfacs, `qfacs/calc.py` and
//! `qfacs/analysis.py`). The bead curve turns a well's PE gMFI into PE molecules per cell;
//! the no-antibody background and the F:P ratio turn that into antibodies bound per cell (ABC);
//! each antibody's titration is then fitted two ways, isotype-subtracted one-site and total
//! binding with a non-specific term, and antigens per cell = Bmax × valency.
//!
//! The measurements come from the caller: FlowGo takes the gMFIs and counts from its own gates.
//! [`read_setup`] reads the setup workbook, [`write_blank_setup`] writes an empty one to fill in
//! and [`write_results`] writes the results workbook;
//! the analysis itself reads no files. Nothing here panics on bad input; problems become [`Issue`]s and flags.

mod analysis;
mod calc;
mod num;
mod report;
mod setup;
mod template;
mod work;
mod workbook;

pub use analysis::{
    CROSS_TOL, DEFAULT_BEAD_R2_MIN, DEFAULT_MIN_EVENTS, DEFAULT_SATURATION_K, FP_ASSUMED, FitRow, ISO_FP,
    ISO_MISSING, Interpolated, Measurements, NO_ISO, NS_SHARE_MAX, Results, Settings, WellResult, WellStat,
    analyze,
};
pub use calc::{
    BEAD_LABELS, BeadCurve, BeadWork, FitResult, FitWork, LinearWork, Model, NdReason, TriedKd, fit_beads,
    fit_work, ns_fit, one_site_fit,
};
pub use report::{ReportInfo, fit_curve, sig3, write_results};
pub use setup::{
    BeadRun, CellLine, Experiment, Issue, LayoutLine, Level, NCOLS, Plate, ROWS, Reagent, Role, Setup, Well,
    expand_wells, isotype_mismatch, validate, well_name,
};
pub use template::write_blank_setup;
pub use work::{FitRowWork, IsotypeWork, WellWork, fit_row_work, well_work};
pub use workbook::{parse_cols, read_setup};
