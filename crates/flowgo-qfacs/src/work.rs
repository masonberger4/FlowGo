//! The working behind a well's and a fit's numbers, for showing the math. It is found by the
//! functions [`analyze`](crate::analyze) uses, from the results they gave.

use crate::analysis::{
    DEFAULT_MW_KDA, DEFAULT_VALENCY, FitRow, Interpolated, Results, WellResult, antibody_fp, blank_wells,
    fit_points, interp_log, isotype_wells, net_points,
};
use crate::calc::{BeadCurve, FitWork, fit_work};
use crate::setup::Setup;

/// The isotype subtracted from a well.
#[derive(Debug, Clone, PartialEq)]
pub struct IsotypeWork<'a> {
    /// Its name.
    pub name: &'a str,
    /// Its wells the value was read from.
    pub wells: Vec<&'a WellResult>,
    /// Its net PE per cell at the well's concentration.
    pub net: Interpolated,
    /// The F:P that was divided by.
    pub fp: f64,
    /// True when that is the antibody's, because the isotype has none.
    pub fp_borrowed: bool,
}

/// What a well's numbers were computed from.
#[derive(Debug, Clone, PartialEq)]
pub struct WellWork<'a> {
    /// The well.
    pub result: &'a WellResult,
    /// The plate's bead curve.
    pub curve: Option<&'a BeadCurve>,
    /// The no-antibody wells whose mean PE is the background.
    pub blanks: Vec<&'a WellResult>,
    /// The reagent's F:P, when there is one to divide by.
    pub fp: Option<f64>,
    /// True when the F:P was blank and 1 was used.
    pub fp_assumed: bool,
    /// The isotype subtracted, when one was.
    pub isotype: Option<IsotypeWork<'a>>,
}

/// The working of a well, or nothing when the results have no such well.
pub fn well_work<'a>(
    setup: &'a Setup,
    results: &'a Results,
    plate: &str,
    well: &str,
) -> Option<WellWork<'a>> {
    let wells = &results.wells;
    let result = wells
        .iter()
        .find(|r| r.well.plate_id == plate && r.well.well == well)?;
    let curve = setup
        .plates
        .iter()
        .rfind(|p| p.plate_id == plate)
        .and_then(|p| results.bead(&p.bead_run));
    let pick = |at: Vec<usize>| at.into_iter().map(|i| &wells[i]).collect::<Vec<_>>();
    let reagent = result.well.reagent.as_deref().and_then(|n| setup.reagent(n));
    let (fp, fp_assumed) = match reagent {
        Some(r) if r.is_isotype => (r.fp_ratio.filter(|f| *f != 0.0), false),
        Some(r) => {
            let (fp, assumed) = antibody_fp(r);
            (Some(fp), assumed)
        }
        None => (None, false),
    };
    let isotype = match (result.iso_name.as_deref(), result.iso_abc) {
        (Some(name), Some(_)) => {
            let at = isotype_wells(setup, wells, name, &result.well);
            let own = setup.reagent(name).and_then(|r| r.fp_ratio).filter(|f| *f != 0.0);
            interp_log(&net_points(wells, &at), result.well.conc_ug_ml)
                .zip(own.or(fp))
                .map(|(net, divided)| IsotypeWork {
                    name,
                    wells: pick(at),
                    net,
                    fp: divided,
                    fp_borrowed: own.is_none(),
                })
        }
        _ => None,
    };
    Some(WellWork {
        result,
        curve,
        blanks: if result.blank_pe.is_some() {
            pick(blank_wells(wells, &result.well))
        } else {
            Vec::new()
        },
        fp,
        fp_assumed,
        isotype,
    })
}

/// What a fit's numbers were computed from.
#[derive(Debug, Clone, PartialEq)]
pub struct FitRowWork<'a> {
    /// The well of each of the row's points, in their order.
    pub wells: Vec<&'a WellResult>,
    /// The fit's working, or nothing when nothing was fitted.
    pub fit: Option<FitWork>,
    /// Antigens bound by one antibody.
    pub valency: f64,
    /// True when the valency was blank and 1 was used.
    pub valency_assumed: bool,
    /// The antibody's molecular weight in kDa.
    pub mw_kda: f64,
}

/// The working of a fit row of these results.
pub fn fit_row_work<'a>(setup: &Setup, results: &'a Results, row: &FitRow) -> FitRowWork<'a> {
    let points = fit_points(&results.wells, &row.cell_line, &row.reagent, row.model);
    let (x, y): (Vec<f64>, Vec<f64>) = row.points.iter().copied().unzip();
    let reagent = setup.reagent(&row.reagent);
    let valency = reagent.and_then(|r| r.valency).filter(|v| *v != 0.0);
    FitRowWork {
        wells: points.iter().map(|(i, _, _)| &results.wells[*i]).collect(),
        fit: fit_work(&row.fit, &x, &y),
        valency: valency.unwrap_or(DEFAULT_VALENCY),
        valency_assumed: valency.is_none(),
        mw_kda: reagent
            .and_then(|r| r.mw_kda)
            .filter(|v| *v != 0.0)
            .unwrap_or(DEFAULT_MW_KDA),
    }
}
