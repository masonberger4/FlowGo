//! Kinetics of a population: `platforms.kinetics`.
//!
//! A statistic of one parameter in equal bins of acquisition time, as
//! FlowJo's Kinetics platform draws it (`flowgo_platforms::kinetics`), with
//! FlowJo's eight statistics for each time range the interface marks.
//!
//! Time is the sample's time parameter in seconds: the value as stored times
//! `$TIMESTEP` (1 when the file has none). A sample without a time parameter
//! uses the event number, as FlowJo does. The events are read one block at a
//! time; the population's time and value are kept, 16 bytes an event, since
//! medians need every value of a bin. Nothing is stored: the interface asks
//! again when a setting changes.

use std::path::Path;

use flowgo_fcs::FcsFile;
use flowgo_gate::{CHUNK_EVENTS, EventSource};
use flowgo_platforms::kinetics::{self, Curve, Settings, Smoothing, Statistic, Threshold, TimeRange};
use serde::{Deserialize, Serialize};

use crate::analysis::Sampled;
use crate::error::AppError;
use crate::plot::{check_mask, read_error, selected};
use crate::session::Session;

/// The most time bins a curve may have.
const MAX_BINS: usize = 4096;
/// The most time ranges one request may summarise.
const MAX_RANGES: usize = 64;

/// The statistic of each bin, by the names the interface sends.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum KineticsStatistic {
    /// The median (FlowJo's default).
    #[default]
    Median,
    /// The arithmetic mean.
    Mean,
    /// The geometric mean of the positive values.
    GeometricMean,
    /// The percentile in `percentile`.
    Percentile,
    /// The percent of events over the threshold.
    PercentOverThreshold,
}

/// Smoothing, by the names the interface sends.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum KineticsSmoothing {
    /// None.
    #[default]
    None,
    /// A moving average.
    MovingAverage,
    /// A Gaussian weighted average.
    Gaussian,
}

/// The arguments of `platforms.kinetics`.
#[derive(Debug, Deserialize, Serialize)]
pub struct KineticsArgs {
    /// The sample.
    pub sample: u64,
    /// The population, or nothing for every event.
    #[serde(default)]
    pub population: Option<u64>,
    /// The position of the Y parameter in the sample.
    pub parameter: usize,
    /// The position of the time parameter. Default the sample's parameter
    /// named "Time", or the event number when it has none.
    #[serde(default)]
    pub time: Option<usize>,
    /// The statistic. Default median.
    #[serde(default)]
    pub statistic: KineticsStatistic,
    /// The percentile, 0 to 100, for the percentile statistic.
    #[serde(default)]
    pub percentile: Option<f64>,
    /// A threshold on the Y parameter's scale.
    #[serde(default)]
    pub threshold: Option<f64>,
    /// Or the threshold as this percentile (0 to 100) of the events in
    /// `threshold_range`.
    #[serde(default)]
    pub threshold_percentile: Option<f64>,
    /// The time range, in seconds, whose events set the threshold.
    #[serde(default)]
    pub threshold_range: Option<(f64, f64)>,
    /// Take the statistic only over the events above the threshold.
    #[serde(default)]
    pub over_threshold_only: bool,
    /// Time bins. Default 256.
    #[serde(default)]
    pub bins: Option<usize>,
    /// The time axis, in seconds. Default the events' first to last time.
    #[serde(default)]
    pub span: Option<(f64, f64)>,
    /// Smoothing.
    #[serde(default)]
    pub smoothing: KineticsSmoothing,
    /// Bins on each side for smoothing. Default 2.
    #[serde(default)]
    pub half_width: Option<usize>,
    /// Time ranges, in seconds, to summarise.
    #[serde(default)]
    pub ranges: Vec<(f64, f64)>,
}

/// FlowJo's statistics of one time range.
#[derive(Debug, Serialize, PartialEq)]
pub struct RangeResult {
    /// Where the range starts.
    pub start_t: f64,
    /// Where it ends.
    pub end_t: f64,
    /// The time of the curve's highest point in it.
    pub peak_t: f64,
    /// The curve's highest value in it.
    pub peak: f64,
    /// The mean of the curve's values in it.
    pub mean_y: f64,
    /// The least squares slope, Y units per second.
    pub slope: f64,
    /// The area under the curve.
    pub auc: f64,
    /// End t minus start t.
    pub dt: f64,
}

/// The answer of `platforms.kinetics`.
#[derive(Debug, Serialize)]
pub struct KineticsResult {
    /// The Y parameter's name.
    pub parameter_name: String,
    /// The time parameter's name, or nothing when the event number stands
    /// in for time.
    pub time_name: Option<String>,
    /// Events of the population.
    pub events: u64,
    /// The time axis, in seconds (or event numbers).
    pub span: (f64, f64),
    /// The threshold that was used, on the Y parameter's scale.
    pub threshold: Option<f64>,
    /// Events in each bin.
    pub counts: Vec<u64>,
    /// The statistic of each bin, before smoothing; nothing for an empty bin.
    pub raw: Vec<Option<f64>>,
    /// The curve as shown, smoothed when smoothing is on.
    pub values: Vec<Option<f64>>,
    /// The statistics of each range asked for, in order; nothing for a range
    /// with no point of the curve in it.
    pub ranges: Vec<Option<RangeResult>>,
}

/// The sample's time parameter: its position and seconds per stored unit.
fn time_parameter(sample: &Sampled, asked: Option<usize>) -> Result<Option<(usize, f64)>, AppError> {
    let position = match asked {
        Some(p) => {
            sample.check(p)?;
            Some(p)
        }
        None => sample
            .names
            .iter()
            .take(sample.file_parameters())
            .position(|n| n.eq_ignore_ascii_case("time")),
    };
    let Some(position) = position else {
        return Ok(None);
    };
    let path = Path::new(&sample.record.path);
    let file = FcsFile::open(path).map_err(|e| AppError::fcs(path, &e))?;
    let timestep = file
        .keyword("$TIMESTEP")
        .map_err(|e| AppError::fcs(path, &e))?
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|t| t.is_finite() && *t > 0.0)
        .unwrap_or(1.0);
    // The event source shows every parameter with the cytometer's FlowJo
    // rescale; time is undone to the stored value first.
    Ok(Some((position, timestep * sample.rescale)))
}

fn percentile(p: f64) -> Result<f64, AppError> {
    if (0.0..=100.0).contains(&p) {
        Ok(p)
    } else {
        Err(AppError::invalid("A percentile is between 0 and 100."))
    }
}

/// A kinetics curve with what it was made from.
pub(crate) struct TimeCurve {
    /// The sample.
    pub sample: Sampled,
    /// The position of its time parameter and the seconds in one unit of it
    /// as the event source shows it, or nothing when the event number stands
    /// in for time.
    pub time: Option<(usize, f64)>,
    /// Events of the population.
    pub events: u64,
    /// The curve and its working.
    pub curve: Curve,
}

impl Session {
    /// A statistic of one parameter of a population against time.
    pub fn kinetics(&self, arguments: &KineticsArgs) -> Result<KineticsResult, AppError> {
        let TimeCurve {
            sample,
            time,
            events,
            curve,
        } = self.time_curve(arguments)?;
        let span = curve.span();
        Ok(KineticsResult {
            parameter_name: sample.names.get(arguments.parameter).cloned().unwrap_or_default(),
            time_name: time.and_then(|(t, _)| sample.names.get(t).cloned()),
            events,
            span: (span.start, span.end),
            threshold: curve.threshold(),
            counts: curve.counts().to_vec(),
            raw: curve.raw().to_vec(),
            values: curve.values().to_vec(),
            ranges: arguments
                .ranges
                .iter()
                .map(|&(a, b)| {
                    curve.range_stats(TimeRange::new(a, b)).map(|s| RangeResult {
                        start_t: s.start_t,
                        end_t: s.end_t,
                        peak_t: s.peak_t,
                        peak: s.peak,
                        mean_y: s.mean_y,
                        slope: s.slope,
                        auc: s.auc,
                        dt: s.dt,
                    })
                })
                .collect(),
        })
    }

    /// The curve behind [`Session::kinetics`], with its working.
    pub(crate) fn time_curve(&self, arguments: &KineticsArgs) -> Result<TimeCurve, AppError> {
        let sample = self.sampled(arguments.sample)?;
        let position = arguments.parameter;
        sample.check(position)?;
        let bins = arguments.bins.unwrap_or(256);
        if !(1..=MAX_BINS).contains(&bins) {
            return Err(AppError::invalid(format!(
                "A kinetics curve has 1 to {MAX_BINS} time bins."
            )));
        }
        if arguments.ranges.len() > MAX_RANGES {
            return Err(AppError::invalid(format!(
                "Ask for at most {MAX_RANGES} time ranges."
            )));
        }
        let statistic = match arguments.statistic {
            KineticsStatistic::Median => Statistic::Median,
            KineticsStatistic::Mean => Statistic::Mean,
            KineticsStatistic::GeometricMean => Statistic::GeometricMean,
            KineticsStatistic::Percentile => Statistic::Percentile(percentile(
                arguments
                    .percentile
                    .ok_or_else(|| AppError::invalid("Give the percentile to plot."))?,
            )?),
            KineticsStatistic::PercentOverThreshold => Statistic::PercentOverThreshold,
        };
        let threshold = match (arguments.threshold, arguments.threshold_percentile) {
            (Some(t), _) if t.is_finite() => Some(Threshold::Absolute(t)),
            (Some(_), _) => return Err(AppError::invalid("The threshold is not a number.")),
            (None, Some(p)) => {
                let (a, b) = arguments
                    .threshold_range
                    .ok_or_else(|| AppError::invalid("Give the time range that sets the threshold."))?;
                Some(Threshold::PercentileOf {
                    range: TimeRange::new(a, b),
                    percentile: percentile(p)?,
                })
            }
            (None, None) => None,
        };
        let half_width = arguments.half_width.unwrap_or(2).clamp(1, bins);
        let settings = Settings {
            bins,
            span: arguments.span.map(|(a, b)| TimeRange::new(a, b)),
            statistic,
            over_threshold_only: arguments.over_threshold_only,
            threshold,
            smoothing: match arguments.smoothing {
                KineticsSmoothing::None => Smoothing::None,
                KineticsSmoothing::MovingAverage => Smoothing::MovingAverage { half_width },
                KineticsSmoothing::Gaussian => Smoothing::Gaussian { half_width },
            },
        };

        let time = time_parameter(&sample, arguments.time)?;
        let wanted: Vec<usize> = match time {
            Some((t, _)) => vec![t, position],
            None => vec![position],
        };
        let (mask, _) = self.population_mask(&sample, arguments.population, &wanted)?;
        let mut source = self.source(&sample, &wanted)?;
        check_mask(mask.as_ref(), source.event_count())?;
        let events = mask.as_ref().map_or(source.event_count(), |m| m.count());
        let keep = usize::try_from(events).unwrap_or(usize::MAX);
        let mut times = Vec::with_capacity(keep);
        let mut values = Vec::with_capacity(keep);
        let mut ys = vec![0.0; CHUNK_EVENTS];
        let mut ts = vec![0.0; CHUNK_EVENTS];
        let total = source.event_count();
        let mut first = 0_u64;
        while first < total {
            let len = (total - first).min(CHUNK_EVENTS as u64) as usize;
            let ys = &mut ys[..len];
            let ts = &mut ts[..len];
            source.read(position, first, ys).map_err(|e| read_error(&e))?;
            if let Some((t, _)) = time {
                source.read(t, first, ts).map_err(|e| read_error(&e))?;
            }
            selected(mask.as_ref(), first as usize, len, |place| {
                times.push(match time {
                    Some((_, seconds)) => ts[place] * seconds,
                    None => (first as usize + place) as f64,
                });
                values.push(ys[place]);
            });
            first += len as u64;
        }

        let curve = kinetics::curve(&times, &values, &settings)
            .map_err(|e| AppError::invalid(format!("No kinetics curve: {e}.")))?;
        Ok(TimeCurve {
            sample,
            time,
            events,
            curve,
        })
    }
}
