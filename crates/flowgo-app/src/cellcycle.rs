//! Cell cycle analysis of a population: `platforms.cellcycle`.
//!
//! The events of one parameter of a population, usually DNA content, are
//! counted into a histogram on a linear axis, one block at a time, and
//! FlowJo's Watson or Dean-Jett-Fox model is fitted to it
//! (`flowgo_platforms::cell_cycle`). The answer has each phase's share, the
//! peak means and CVs, and each phase's curve to draw over the histogram.
//! Memory use is the histogram and one block of events, whatever the size of
//! the sample. Nothing is stored: the interface asks again when a setting
//! changes.

use flowgo_gate::{CHUNK_EVENTS, EventSource};
use flowgo_platforms::Histogram;
use flowgo_platforms::cell_cycle::{self, Model, Peak, Settings};
use serde::{Deserialize, Serialize};

use crate::error::AppError;
use crate::plot::{check_mask, read_error, selected};
use crate::session::Session;

/// The most bins a cell cycle histogram may have.
const MAX_BINS: usize = 4096;
/// Bins when none are asked for.
const DEFAULT_BINS: usize = 512;

/// The models, by the names the interface sends.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CellCycleModel {
    /// Watson (pragmatic).
    #[default]
    Watson,
    /// Dean-Jett-Fox.
    DeanJettFox,
}

/// The arguments of `platforms.cellcycle`.
#[derive(Debug, Deserialize)]
pub struct CellCycleArgs {
    /// The sample.
    pub sample: u64,
    /// The population, or nothing for every event.
    #[serde(default)]
    pub population: Option<u64>,
    /// The position of the DNA parameter in the sample.
    pub parameter: usize,
    /// The model.
    #[serde(default)]
    pub model: CellCycleModel,
    /// The low end of the histogram. Default 0.
    #[serde(default)]
    pub min: Option<f64>,
    /// The high end of the histogram. Default the parameter's range.
    #[serde(default)]
    pub max: Option<f64>,
    /// Bins of the histogram. Default 512.
    #[serde(default)]
    pub bins: Option<usize>,
    /// Where to look for the G1 peak.
    #[serde(default)]
    pub g1_range: Option<(f64, f64)>,
    /// Where to look for the G2 peak.
    #[serde(default)]
    pub g2_range: Option<(f64, f64)>,
    /// The G2 mean fixed at this multiple of the G1 mean.
    #[serde(default)]
    pub g2_g1_ratio: Option<f64>,
    /// The same CV for both peaks.
    #[serde(default)]
    pub equal_cv: bool,
}

/// One peak in the answer.
#[derive(Debug, Serialize, PartialEq)]
pub struct PeakResult {
    /// Its mean.
    pub mean: f64,
    /// Its standard deviation.
    pub sd: f64,
    /// Its CV, in percent.
    pub cv: f64,
    /// Its events.
    pub count: f64,
    /// Its share of the modelled events, in percent.
    pub percent: f64,
}

impl From<Peak> for PeakResult {
    fn from(p: Peak) -> Self {
        Self {
            mean: p.mean,
            sd: p.sd,
            cv: p.cv,
            count: p.count,
            percent: p.percent,
        }
    }
}

/// The answer of `platforms.cellcycle`.
#[derive(Debug, Serialize)]
pub struct CellCycleResult {
    /// The parameter's name.
    pub parameter_name: String,
    /// The model that was fitted.
    pub model: CellCycleModel,
    /// Events of the population.
    pub events: u64,
    /// Events on the histogram's scale.
    pub on_scale: u64,
    /// The G0/G1 peak.
    pub g1: PeakResult,
    /// Events in S phase.
    pub s_count: f64,
    /// S phase share, in percent.
    pub s_percent: f64,
    /// The G2/M peak.
    pub g2: PeakResult,
    /// The G2 mean over the G1 mean.
    pub g2_g1_ratio: f64,
    /// Root mean square of observed minus modelled counts.
    pub rmsd: f64,
    /// The part of the axis that was modelled.
    pub fit_range: (f64, f64),
    /// The histogram's low end.
    pub min: f64,
    /// The histogram's high end.
    pub max: f64,
    /// The histogram's counts.
    pub counts: Vec<f64>,
    /// G0/G1's modelled events in each bin.
    pub curve_g1: Vec<f64>,
    /// S phase's modelled events in each bin.
    pub curve_s: Vec<f64>,
    /// G2/M's modelled events in each bin.
    pub curve_g2: Vec<f64>,
}

impl Session {
    /// Fits a cell cycle model to one parameter of a population.
    pub fn cell_cycle(&self, arguments: &CellCycleArgs) -> Result<CellCycleResult, AppError> {
        let sample = self.sampled(arguments.sample)?;
        let position = arguments.parameter;
        sample.check(position)?;
        let (_, range) = sample.described(position);
        let min = arguments.min.unwrap_or(0.0);
        let max = arguments
            .max
            .or_else(|| (range.is_finite() && range > min).then_some(range))
            .ok_or_else(|| {
                AppError::invalid("Give the high end of the histogram: the parameter has no range.")
            })?;
        let bins = arguments.bins.unwrap_or(DEFAULT_BINS);
        if !(1..=MAX_BINS).contains(&bins) {
            return Err(AppError::invalid(format!(
                "A cell cycle histogram has 1 to {MAX_BINS} bins."
            )));
        }
        if !(min.is_finite() && max.is_finite() && max > min) {
            return Err(AppError::invalid(
                "The histogram's high end must be above its low end.",
            ));
        }

        let (mask, _) = self.population_mask(&sample, arguments.population, &[position])?;
        let mut source = self.source(&sample, &[position])?;
        check_mask(mask.as_ref(), source.event_count())?;
        let events = mask.as_ref().map_or(source.event_count(), |m| m.count());
        let mut counts = vec![0.0; bins];
        let scale = bins as f64 / (max - min);
        let mut on_scale = 0_u64;
        let mut xs = vec![0.0; CHUNK_EVENTS];
        let total = source.event_count();
        let mut first = 0_u64;
        while first < total {
            let len = (total - first).min(CHUNK_EVENTS as u64) as usize;
            let xs = &mut xs[..len];
            source.read(position, first, xs).map_err(|e| read_error(&e))?;
            selected(mask.as_ref(), first as usize, len, |place| {
                let x = xs[place];
                if x.is_finite() && x >= min && x < max {
                    let bin = (((x - min) * scale) as usize).min(bins - 1);
                    counts[bin] += 1.0;
                    on_scale += 1;
                }
            });
            first += len as u64;
        }

        let hist = Histogram::new(min, max, counts)
            .ok_or_else(|| AppError::internal("The cell cycle histogram is not valid."))?;
        let settings = Settings {
            model: match arguments.model {
                CellCycleModel::Watson => Model::Watson,
                CellCycleModel::DeanJettFox => Model::DeanJettFox,
            },
            g1_range: arguments.g1_range,
            g2_range: arguments.g2_range,
            g2_g1_ratio: arguments.g2_g1_ratio,
            equal_cv: arguments.equal_cv,
        };
        let fitted = cell_cycle::fit(&hist, &settings)
            .map_err(|e| AppError::invalid(format!("No cell cycle: {e}.")))?;
        Ok(CellCycleResult {
            parameter_name: sample.names.get(position).cloned().unwrap_or_default(),
            model: arguments.model,
            events,
            on_scale,
            g1: fitted.g1.into(),
            s_count: fitted.s_count,
            s_percent: fitted.s_percent,
            g2: fitted.g2.into(),
            g2_g1_ratio: fitted.g2_g1_ratio,
            rmsd: fitted.rmsd,
            fit_range: fitted.fit_range,
            min,
            max,
            counts: hist.counts().to_vec(),
            curve_g1: fitted.curves.g1,
            curve_s: fitted.curves.s,
            curve_g2: fitted.curves.g2,
        })
    }
}
