//! Proliferation (dye dilution) analysis of a population:
//! `platforms.proliferation`.
//!
//! The events of one dye parameter of a population are counted, one block at
//! a time, into a histogram of log10 fluorescence, and FlowJo's proliferation
//! model is fitted to it (`flowgo_platforms::proliferation`): one peak per
//! generation at a fixed ratio, one shared CV. The answer has each
//! generation's events and share, FlowJo's indices, and each generation's
//! curve to draw over the histogram. Memory use is the histogram and one
//! block of events, whatever the size of the sample. Nothing is stored: the
//! interface asks again when a setting changes.

use flowgo_platforms::Histogram;
use flowgo_platforms::proliferation::{self, MAX_PEAKS, ProliferationWork, Settings};
use serde::{Deserialize, Serialize};

use crate::analysis::Sampled;
use crate::binned::Binned;
use crate::error::AppError;
use crate::session::Session;

/// The most bins a proliferation histogram may have.
const MAX_BINS: usize = 4096;
/// Bins when none are asked for.
const DEFAULT_BINS: usize = 256;
/// Decades shown below the top of the scale when no low end is given.
const DEFAULT_DECADES: f64 = 5.0;

/// The arguments of `platforms.proliferation`.
#[derive(Debug, Deserialize, Serialize)]
pub struct ProliferationArgs {
    /// The sample.
    pub sample: u64,
    /// The population, or nothing for every event.
    #[serde(default)]
    pub population: Option<u64>,
    /// The position of the dye parameter in the sample.
    pub parameter: usize,
    /// The low end of the histogram, in fluorescence. Default five decades
    /// under the high end.
    #[serde(default)]
    pub min: Option<f64>,
    /// The high end of the histogram, in fluorescence. Default the
    /// parameter's range.
    #[serde(default)]
    pub max: Option<f64>,
    /// Bins of the histogram. Default 256.
    #[serde(default)]
    pub bins: Option<usize>,
    /// Generation 0 fixed at this fluorescence (FlowJo's "Zero").
    #[serde(default)]
    pub generation0: Option<f64>,
    /// The peak ratio fixed at this value (FlowJo's "Ratio").
    #[serde(default)]
    pub ratio: Option<f64>,
    /// The CV of every peak fixed at this value, in percent (FlowJo's "CV").
    #[serde(default)]
    pub cv: Option<f64>,
    /// How many generations to model, generation 0 included.
    #[serde(default)]
    pub peaks: Option<usize>,
}

/// One generation in the answer.
#[derive(Debug, Serialize, PartialEq)]
pub struct GenerationResult {
    /// 0 for undivided cells.
    pub index: usize,
    /// Its peak's position, in fluorescence.
    pub mean: f64,
    /// Its fitted events.
    pub count: f64,
    /// Its share of all generations, in percent.
    pub percent: f64,
}

/// The answer of `platforms.proliferation`.
#[derive(Debug, Serialize)]
pub struct ProliferationResult {
    /// The parameter's name.
    pub parameter_name: String,
    /// Events of the population.
    pub events: u64,
    /// Events on the histogram's scale.
    pub on_scale: u64,
    /// Each generation, generation 0 first.
    pub generations: Vec<GenerationResult>,
    /// The ratio of each peak's fluorescence to the one before.
    pub ratio: f64,
    /// The CV of every peak, in percent.
    pub cv: f64,
    /// Average divisions of a starting cell, undivided ones included.
    pub division_index: f64,
    /// Average divisions of the cells that divided, or nothing when none did.
    pub proliferation_index: Option<f64>,
    /// Percent of the starting cells that divided.
    pub percent_divided: f64,
    /// Fold expansion of the culture.
    pub expansion_index: f64,
    /// Fold expansion of the cells that divided, or nothing when none did.
    pub replication_index: Option<f64>,
    /// Root mean square of observed minus modelled counts.
    pub rmsd: f64,
    /// The histogram's low end, in log10 fluorescence.
    pub log_min: f64,
    /// The histogram's high end, in log10 fluorescence.
    pub log_max: f64,
    /// The histogram's counts.
    pub counts: Vec<f64>,
    /// Each generation's modelled events in each bin, generation 0 first.
    pub curves: Vec<Vec<f64>>,
}

fn positive(value: Option<f64>, what: &str) -> Result<Option<f64>, AppError> {
    match value {
        Some(v) if !(v.is_finite() && v > 0.0) => Err(AppError::invalid(format!("{what} must be above 0."))),
        other => Ok(other),
    }
}

/// A fitted proliferation model with what it was fitted to.
pub(crate) struct DyeFit {
    /// The sample.
    pub sample: Sampled,
    /// The low and high end of the scale, in fluorescence.
    pub ends: (f64, f64),
    /// Where its events went.
    pub binned: Binned,
    /// The histogram of log10 fluorescence.
    pub hist: Histogram,
    /// The model and its working.
    pub work: ProliferationWork,
}

impl Session {
    /// Fits FlowJo's proliferation model to one parameter of a population.
    pub fn proliferation(&self, arguments: &ProliferationArgs) -> Result<ProliferationResult, AppError> {
        let DyeFit {
            sample,
            binned,
            hist,
            work,
            ..
        } = self.dye_fit(arguments)?;
        let fitted = work.result;
        Ok(ProliferationResult {
            parameter_name: sample.names.get(arguments.parameter).cloned().unwrap_or_default(),
            events: binned.events,
            on_scale: binned.on_scale,
            generations: fitted
                .generations
                .iter()
                .map(|g| GenerationResult {
                    index: g.index,
                    mean: g.mean,
                    count: g.count,
                    percent: g.percent,
                })
                .collect(),
            ratio: fitted.ratio,
            cv: fitted.cv * 100.0,
            division_index: fitted.indices.division_index,
            proliferation_index: fitted.indices.proliferation_index,
            percent_divided: fitted.indices.percent_divided,
            expansion_index: fitted.indices.expansion_index,
            replication_index: fitted.indices.replication_index,
            rmsd: fitted.rmsd,
            log_min: hist.lo(),
            log_max: hist.hi(),
            counts: hist.counts().to_vec(),
            curves: fitted.curves,
        })
    }

    /// The fit behind [`Session::proliferation`], with its working.
    pub(crate) fn dye_fit(&self, arguments: &ProliferationArgs) -> Result<DyeFit, AppError> {
        let sample = self.sampled(arguments.sample)?;
        let position = arguments.parameter;
        sample.check(position)?;
        let (_, range) = sample.described(position);
        let range = range / sample.rescale;
        let max = positive(arguments.max, "The histogram's high end")?
            .or_else(|| (range.is_finite() && range > 0.0).then_some(range))
            .ok_or_else(|| {
                AppError::invalid("Give the high end of the histogram: the parameter has no range.")
            })?;
        let min =
            positive(arguments.min, "The histogram's low end")?.unwrap_or(max / 10f64.powf(DEFAULT_DECADES));
        if max <= min {
            return Err(AppError::invalid(
                "The histogram's high end must be above its low end.",
            ));
        }
        let bins = arguments.bins.unwrap_or(DEFAULT_BINS);
        if !(1..=MAX_BINS).contains(&bins) {
            return Err(AppError::invalid(format!(
                "A proliferation histogram has 1 to {MAX_BINS} bins."
            )));
        }
        if arguments.peaks.is_some_and(|p| !(1..=MAX_PEAKS).contains(&p)) {
            return Err(AppError::invalid(format!(
                "A proliferation model has 1 to {MAX_PEAKS} generations."
            )));
        }
        let generation0 = positive(arguments.generation0, "Generation 0")?;
        let ratio = positive(arguments.ratio, "The peak ratio")?;
        let cv = positive(arguments.cv, "The CV")?;

        let (lo, hi) = (min.log10(), max.log10());
        let scale = bins as f64 / (hi - lo);
        let mut binned = self.binned(&sample, arguments.population, position, (min, max), bins, |x| {
            (x.log10() - lo) * scale
        })?;
        let counts = std::mem::take(&mut binned.counts);
        let hist = Histogram::new(lo, hi, counts)
            .ok_or_else(|| AppError::internal("The proliferation histogram is not valid."))?;
        let settings = Settings {
            generation0: generation0.map(f64::log10),
            ratio,
            cv: cv.map(|c| c / 100.0),
            peaks: arguments.peaks,
        };
        let work = proliferation::work(&hist, &settings)
            .map_err(|e| AppError::invalid(format!("No proliferation model: {e}.")))?;
        Ok(DyeFit {
            sample,
            ends: (min, max),
            binned,
            hist,
            work,
        })
    }
}
