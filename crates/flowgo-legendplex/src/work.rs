//! The working behind an analyte's numbers, for showing the math. It is found by the functions
//! [`analyze`](crate::analyze) uses, from the same setup and bead statistics.

use std::collections::BTreeMap;

use crate::analysis::{
    Analyte, AnalyteResult, BeadStat, LimitWork, Measurements, Results, SampleResult, Settings, Setup,
    StandardWell, WellResult, averaged, level_concentration, limit, standards_of,
};
use crate::curve::{FitWork, fit_work};
use crate::num::mean_sd;

/// What one analyte's numbers were computed from.
#[derive(Debug, Clone, PartialEq)]
pub struct AnalyteWork<'a> {
    /// The analyte, as the setup has it.
    pub analyte: &'a Analyte,
    /// What the analysis gave for it.
    pub result: &'a AnalyteResult,
    /// The standard wells that count, by level; level 0 is the blank.
    pub levels: BTreeMap<u8, Vec<(String, BeadStat)>>,
    /// The standard well of each point of the fit, in its order.
    pub wells: Vec<&'a StandardWell>,
    /// The fit, when there is a curve.
    pub fit: Option<FitWork>,
    /// The limit of detection, when there is a blank.
    pub lod: Option<LimitWork>,
    /// The limit of quantification, when there is a blank.
    pub loq: Option<LimitWork>,
}

/// The working of an analyte, or nothing when the results have no such analyte.
pub fn analyte_work<'a>(
    setup: &'a Setup,
    data: &Measurements,
    results: &'a Results,
    name: &str,
) -> Option<AnalyteWork<'a>> {
    let analyte = setup.analytes.iter().find(|a| a.name == name)?;
    let result = results.analytes.iter().find(|a| a.name == name)?;
    let standards = standards_of(setup, data, analyte);
    let fit = fit_work(&standards.xy(), analyte.model.unwrap_or(setup.settings.model));
    let curve = fit.as_ref().map(|f| &f.curve);
    let blanks = standards.blanks();
    let (lod, loq) = (
        limit(&blanks, curve, setup.settings.lod_sd),
        limit(&blanks, curve, setup.settings.loq_sd),
    );
    Some(AnalyteWork {
        analyte,
        result,
        // Points at zero concentration are not fitted.
        wells: standards
            .points
            .iter()
            .filter(|(_, x, _)| *x > 0.0 && x.is_finite())
            .map(|(w, _, _)| *w)
            .collect(),
        levels: standards.by_level,
        fit,
        lod,
        loq,
    })
}

impl AnalyteWork<'_> {
    /// The known concentration of a standard level.
    pub fn expected(&self, setup: &Setup, level: u8) -> f64 {
        level_concentration(setup, self.analyte, level)
    }
}

/// What a sample's mean and CV were computed from.
#[derive(Debug, Clone, PartialEq)]
pub struct SampleWork<'a> {
    /// What the analysis gave.
    pub result: &'a SampleResult,
    /// Its wells, each with the value that was averaged, or nothing when it was left out.
    pub wells: Vec<(&'a WellResult, Option<f64>)>,
    /// The sd of the values averaged, with two or more.
    pub sd: Option<f64>,
}

/// The working of a sample, or nothing when the results have no such sample.
pub fn sample_work<'a>(
    settings: &Settings,
    results: &'a Results,
    sample: &str,
    analyte: &str,
) -> Option<SampleWork<'a>> {
    let result = results
        .samples
        .iter()
        .find(|s| s.sample == sample && s.analyte == analyte)?;
    let wells: Vec<_> = results
        .wells
        .iter()
        .filter(|w| !w.is_standard && w.sample == sample && w.analyte == analyte)
        .map(|w| (w, averaged(settings, w)))
        .collect();
    let values: Vec<f64> = wells.iter().filter_map(|w| w.1).collect();
    Some(SampleWork {
        result,
        sd: (values.len() > 1).then(|| mean_sd(&values).1),
        wells,
    })
}
