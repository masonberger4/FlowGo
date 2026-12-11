//! Kinetics: a statistic of one parameter plotted against acquisition time,
//! like FlowJo's Kinetics platform, with its time ranges and their summary
//! statistics.
//!
//! What FlowJo's documentation says, and this module follows:
//!
//! * The curve is a statistic of the Y parameter's scaled values in each time
//!   interval: median (FlowJo's default), mean, geometric mean, any
//!   percentile ("Entering 50 in the percentile value generates the same
//!   graph as Median"), or the percent of events over a threshold `T`.
//! * The first four can be taken over all events or only over the events
//!   above the threshold ("for cells > T").
//! * The threshold is a value on the Y parameter's scale, or a percentile of
//!   the events in a time range, by default the 95th percentile of the first
//!   range, taken to be the background before stimulation.
//! * Smoothing is a moving average centred on each bin, or a Gaussian that
//!   weights bins near the centre more; both move one bin at a time.
//! * Each time range has eight statistics: Start t, End t, Peak t, Peak,
//!   Mean Y, Slope (of a fitted line), AUC (numerical integration) and dt
//!   (End t minus Start t). See [`RangeStats`].
//! * Time is the collected time parameter, decoded with `$TIMESTEP`; with no
//!   time parameter, the event number stands in for it ([`event_time`]).
//!
//! FlowGo's own choices, where the documentation is silent and none of
//! Mase's workspaces holds a kinetics analysis to check against:
//!
//! * [`Settings::default`] has 256 equal time bins over the events' time span.
//! * Median and percentiles interpolate linearly between ranked values (the
//!   median of an even count is the mean of the two middle values).
//! * The geometric mean is taken over the bin's positive values only.
//! * A bin with no event (or, with "for cells > T", no event over `T`) has no
//!   value. Smoothing skips such bins, range statistics skip them, and AUC
//!   joins the bins on either side of them.
//! * Smoothing reaches `half_width` bins each side; the Gaussian's standard
//!   deviation is `half_width / 2` bins.
//! * Range statistics are taken on the curve as shown (smoothed when
//!   smoothing is on), over the bins whose centre lies in the range. Slope is
//!   the least squares slope of Y on bin centre time, AUC the trapezoid rule
//!   over the same points, in Y units times seconds.
//! * FlowJo's "Auto-calculate" ranges are not built here; ranges come from
//!   the caller.
//!
//! Memory: the curve keeps one value per bin. Building it copies the Y value
//! of each event once (8 bytes an event) so bins can be ranked for medians;
//! nothing else grows with the event count.

use std::fmt;

/// What the curve plots in each time bin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Statistic {
    /// The median of the Y values (FlowJo's default).
    Median,
    /// The arithmetic mean.
    Mean,
    /// The geometric mean of the positive values.
    GeometricMean,
    /// A percentile, 0 to 100.
    Percentile(f64),
    /// The percent of events whose Y value is over the threshold.
    PercentOverThreshold,
}

/// How the threshold `T` is set.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Threshold {
    /// A value on the Y parameter's scale.
    Absolute(f64),
    /// A percentile (0 to 100) of the Y values of the events in a time
    /// range, such as the 95th percentile of the background before
    /// stimulation.
    PercentileOf {
        /// The time range whose events set the threshold.
        range: TimeRange,
        /// The percentile, 0 to 100.
        percentile: f64,
    },
}

/// Smoothing of the curve.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Smoothing {
    /// The raw statistic of each bin.
    #[default]
    None,
    /// The plain mean of the bins up to `half_width` either side.
    MovingAverage {
        /// Bins on each side of the centre bin.
        half_width: usize,
    },
    /// A Gaussian weighted mean of the bins up to `half_width` either side,
    /// with a standard deviation of `half_width / 2` bins.
    Gaussian {
        /// Bins on each side of the centre bin.
        half_width: usize,
    },
}

/// A span of time, in the same units as the event times (seconds when the
/// times come from [`seconds`]). Both ends are included.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimeRange {
    /// Where the range starts.
    pub start: f64,
    /// Where the range ends.
    pub end: f64,
}

impl TimeRange {
    /// The range from `start` to `end`, in either order.
    #[must_use]
    pub fn new(start: f64, end: f64) -> Self {
        if end < start {
            Self {
                start: end,
                end: start,
            }
        } else {
            Self { start, end }
        }
    }

    fn contains(self, t: f64) -> bool {
        t >= self.start && t <= self.end
    }
}

/// The settings of a kinetics curve.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// Equal time bins over the time axis.
    pub bins: usize,
    /// The time axis; `None` spans the events' first to last time.
    pub span: Option<TimeRange>,
    /// What each bin shows.
    pub statistic: Statistic,
    /// Take the statistic only over events above the threshold ("for cells
    /// > T"). [`Statistic::PercentOverThreshold`] always uses the threshold.
    pub over_threshold_only: bool,
    /// The threshold, needed by [`Statistic::PercentOverThreshold`] and by
    /// `over_threshold_only`.
    pub threshold: Option<Threshold>,
    /// Smoothing of the curve.
    pub smoothing: Smoothing,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            bins: 256,
            span: None,
            statistic: Statistic::Median,
            over_threshold_only: false,
            threshold: None,
            smoothing: Smoothing::None,
        }
    }
}

/// Why a curve could not be built.
#[derive(Debug, Clone, PartialEq)]
pub enum KineticsError {
    /// The time and Y columns differ in length.
    LengthMismatch {
        /// Event times.
        times: usize,
        /// Y values.
        values: usize,
    },
    /// No event has a finite time and Y value inside the time span.
    NoEvents,
    /// The time span has no width, or `bins` is zero.
    BadAxis,
    /// A percentile is outside 0 to 100, or not a number.
    BadPercentile(f64),
    /// The statistic needs a threshold and none was given.
    MissingThreshold,
    /// The threshold's time range holds no event.
    EmptyThresholdRange,
}

impl fmt::Display for KineticsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LengthMismatch { times, values } => {
                write!(f, "{times} event times but {values} values")
            }
            Self::NoEvents => f.write_str("no event inside the time span"),
            Self::BadAxis => f.write_str("the time axis has no width or no bins"),
            Self::BadPercentile(p) => write!(f, "percentile {p} is not between 0 and 100"),
            Self::MissingThreshold => f.write_str("this statistic needs a threshold"),
            Self::EmptyThresholdRange => f.write_str("the threshold's time range has no events"),
        }
    }
}

impl std::error::Error for KineticsError {}

/// A kinetics curve: one point per time bin.
#[derive(Debug, Clone, PartialEq)]
pub struct Curve {
    span: TimeRange,
    threshold: Option<f64>,
    counts: Vec<u64>,
    raw: Vec<Option<f64>>,
    shown: Vec<Option<f64>>,
}

impl Curve {
    /// The time axis.
    #[must_use]
    pub fn span(&self) -> TimeRange {
        self.span
    }

    /// The threshold `T` in Y units, when one was used.
    #[must_use]
    pub fn threshold(&self) -> Option<f64> {
        self.threshold
    }

    /// The number of bins.
    #[must_use]
    pub fn bins(&self) -> usize {
        self.counts.len()
    }

    /// The width of a bin.
    #[must_use]
    pub fn bin_width(&self) -> f64 {
        (self.span.end - self.span.start) / self.counts.len() as f64
    }

    /// The time at the centre of bin `i`.
    #[must_use]
    pub fn center(&self, i: usize) -> f64 {
        self.span.start + (i as f64 + 0.5) * self.bin_width()
    }

    /// The events in each bin (all of them, whatever the threshold).
    #[must_use]
    pub fn counts(&self) -> &[u64] {
        &self.counts
    }

    /// The statistic of each bin before smoothing; `None` for a bin with no
    /// value.
    #[must_use]
    pub fn raw(&self) -> &[Option<f64>] {
        &self.raw
    }

    /// The curve as shown: smoothed when the settings smooth, else the raw
    /// statistic. What [`Curve::range_stats`] and "Copy Time Series" use.
    #[must_use]
    pub fn values(&self) -> &[Option<f64>] {
        &self.shown
    }

    /// The (time, value) points of the curve as shown, skipping empty bins.
    pub fn points(&self) -> impl Iterator<Item = (f64, f64)> + '_ {
        self.shown
            .iter()
            .enumerate()
            .filter_map(|(i, v)| v.map(|v| (self.center(i), v)))
    }

    /// FlowJo's eight statistics of a time range, on the curve as shown;
    /// `None` when no bin with a value has its centre in the range.
    #[must_use]
    pub fn range_stats(&self, range: TimeRange) -> Option<RangeStats> {
        let pts: Vec<(f64, f64)> = self.points().filter(|&(t, _)| range.contains(t)).collect();
        let &(t0, y0) = pts.first()?;
        let (mut peak_t, mut peak) = (t0, y0);
        for &(t, y) in &pts {
            if y > peak {
                (peak_t, peak) = (t, y);
            }
        }
        let n = pts.len() as f64;
        let mean_t = pts.iter().map(|p| p.0).sum::<f64>() / n;
        let mean_y = pts.iter().map(|p| p.1).sum::<f64>() / n;
        let sxx: f64 = pts.iter().map(|p| (p.0 - mean_t).powi(2)).sum();
        let sxy: f64 = pts.iter().map(|p| (p.0 - mean_t) * (p.1 - mean_y)).sum();
        let slope = if sxx > 0.0 { sxy / sxx } else { 0.0 };
        let auc = pts
            .windows(2)
            .map(|w| (w[1].0 - w[0].0) * (w[0].1 + w[1].1) / 2.0)
            .sum();
        Some(RangeStats {
            start_t: range.start,
            end_t: range.end,
            peak_t,
            peak,
            mean_y,
            slope,
            auc,
            dt: range.end - range.start,
        })
    }
}

/// FlowJo's summary statistics of one time range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RangeStats {
    /// "The time in seconds that a time range begins."
    pub start_t: f64,
    /// "The ending time in seconds of a time range."
    pub end_t: f64,
    /// The time of the curve's highest value in the range.
    pub peak_t: f64,
    /// The curve's highest value in the range.
    pub peak: f64,
    /// The mean of the curve's values in the range.
    pub mean_y: f64,
    /// The slope of the least squares line through the range's points, in Y
    /// units per time unit.
    pub slope: f64,
    /// The area under the curve over the range (trapezoid rule).
    pub auc: f64,
    /// End t minus Start t.
    pub dt: f64,
}

/// Event times in seconds from the raw values of a time parameter:
/// `raw * timestep`, `$TIMESTEP` being the seconds per time unit.
pub fn seconds(raw: &[f64], timestep: f64) -> Vec<f64> {
    raw.iter().map(|&t| t * timestep).collect()
}

/// A stand-in time for files with no time parameter: the event number,
/// counted from 0, as FlowJo substitutes it.
pub fn event_time(events: usize) -> Vec<f64> {
    (0..events).map(|i| i as f64).collect()
}

/// Builds the kinetics curve of the Y values against the event times.
///
/// Events whose time or value is not finite, or whose time is outside the
/// span, are left out.
///
/// # Errors
///
/// See [`KineticsError`].
pub fn curve(times: &[f64], values: &[f64], settings: &Settings) -> Result<Curve, KineticsError> {
    if times.len() != values.len() {
        return Err(KineticsError::LengthMismatch {
            times: times.len(),
            values: values.len(),
        });
    }
    if let Statistic::Percentile(p) = settings.statistic {
        check_percentile(p)?;
    }
    let span = match settings.span {
        Some(s) => s,
        None => {
            let mut lo = f64::INFINITY;
            let mut hi = f64::NEG_INFINITY;
            for (&t, &y) in times.iter().zip(values) {
                if t.is_finite() && y.is_finite() {
                    lo = lo.min(t);
                    hi = hi.max(t);
                }
            }
            if lo > hi {
                return Err(KineticsError::NoEvents);
            }
            TimeRange { start: lo, end: hi }
        }
    };
    let width = span.end - span.start;
    if settings.bins == 0 || !width.is_finite() || width <= 0.0 {
        return Err(KineticsError::BadAxis);
    }

    let threshold = match settings.threshold {
        Some(Threshold::Absolute(t)) => Some(t),
        Some(Threshold::PercentileOf { range, percentile }) => {
            check_percentile(percentile)?;
            let mut v: Vec<f64> = times
                .iter()
                .zip(values)
                .filter(|&(&t, &y)| y.is_finite() && range.contains(t))
                .map(|(_, &y)| y)
                .collect();
            if v.is_empty() {
                return Err(KineticsError::EmptyThresholdRange);
            }
            v.sort_unstable_by(f64::total_cmp);
            Some(ranked(&v, percentile))
        }
        None => None,
    };
    let needs_threshold =
        settings.over_threshold_only || settings.statistic == Statistic::PercentOverThreshold;
    if needs_threshold && threshold.is_none() {
        return Err(KineticsError::MissingThreshold);
    }

    // Bucket the events by bin: count, then place, so the Y values sit in
    // one buffer with each bin's values together.
    let bins = settings.bins;
    let bin_of = |t: f64| -> Option<usize> {
        if !t.is_finite() || !span.contains(t) {
            return None;
        }
        let b = ((t - span.start) / width * bins as f64) as usize;
        Some(b.min(bins - 1))
    };
    let mut counts = vec![0u64; bins];
    for (&t, &y) in times.iter().zip(values) {
        if y.is_finite()
            && let Some(b) = bin_of(t)
        {
            counts[b] += 1;
        }
    }
    if counts.iter().all(|&c| c == 0) {
        return Err(KineticsError::NoEvents);
    }
    let mut starts = Vec::with_capacity(bins + 1);
    let mut acc = 0usize;
    starts.push(0);
    for &c in &counts {
        acc += c as usize;
        starts.push(acc);
    }
    let mut fill = starts.clone();
    let mut buf = vec![0.0f64; acc];
    for (&t, &y) in times.iter().zip(values) {
        if y.is_finite()
            && let Some(b) = bin_of(t)
        {
            buf[fill[b]] = y;
            fill[b] += 1;
        }
    }

    let raw: Vec<Option<f64>> = (0..bins)
        .map(|b| {
            let bin = &mut buf[starts[b]..starts[b + 1]];
            bin_statistic(bin, settings, threshold)
        })
        .collect();
    let shown = smooth(&raw, settings.smoothing);
    Ok(Curve {
        span,
        threshold,
        counts,
        raw,
        shown,
    })
}

fn check_percentile(p: f64) -> Result<(), KineticsError> {
    if (0.0..=100.0).contains(&p) {
        Ok(())
    } else {
        Err(KineticsError::BadPercentile(p))
    }
}

/// The statistic of one bin's values (reordered in place).
fn bin_statistic(bin: &mut [f64], settings: &Settings, threshold: Option<f64>) -> Option<f64> {
    if bin.is_empty() {
        return None;
    }
    if settings.statistic == Statistic::PercentOverThreshold {
        let t = threshold?;
        let over = bin.iter().filter(|&&y| y > t).count();
        return Some(100.0 * over as f64 / bin.len() as f64);
    }
    let vals: &mut [f64] = if settings.over_threshold_only {
        let t = threshold?;
        // Move the values over T to the front.
        let mut k = 0;
        for i in 0..bin.len() {
            if bin[i] > t {
                bin.swap(i, k);
                k += 1;
            }
        }
        &mut bin[..k]
    } else {
        bin
    };
    if vals.is_empty() {
        return None;
    }
    match settings.statistic {
        Statistic::Median => {
            vals.sort_unstable_by(f64::total_cmp);
            Some(ranked(vals, 50.0))
        }
        Statistic::Percentile(p) => {
            vals.sort_unstable_by(f64::total_cmp);
            Some(ranked(vals, p))
        }
        Statistic::Mean => Some(vals.iter().sum::<f64>() / vals.len() as f64),
        Statistic::GeometricMean => {
            let (sum, n) = vals
                .iter()
                .filter(|&&y| y > 0.0)
                .fold((0.0, 0usize), |(s, n), &y| (s + y.ln(), n + 1));
            (n > 0).then(|| (sum / n as f64).exp())
        }
        Statistic::PercentOverThreshold => None,
    }
}

/// The `p`th percentile of sorted values, interpolating between ranks.
fn ranked(sorted: &[f64], p: f64) -> f64 {
    let pos = p / 100.0 * (sorted.len() - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    sorted[lo] + (sorted[hi] - sorted[lo]) * (pos - lo as f64)
}

fn smooth(raw: &[Option<f64>], smoothing: Smoothing) -> Vec<Option<f64>> {
    let (half, gaussian) = match smoothing {
        Smoothing::None => return raw.to_vec(),
        Smoothing::MovingAverage { half_width } => (half_width, false),
        Smoothing::Gaussian { half_width } => (half_width, true),
    };
    if half == 0 {
        return raw.to_vec();
    }
    let sigma = half as f64 / 2.0;
    let weights: Vec<f64> = (0..=half)
        .map(|d| {
            if gaussian {
                (-0.5 * (d as f64 / sigma).powi(2)).exp()
            } else {
                1.0
            }
        })
        .collect();
    (0..raw.len())
        .map(|i| {
            raw[i]?;
            let lo = i.saturating_sub(half);
            let hi = (i + half).min(raw.len() - 1);
            let (mut s, mut w) = (0.0, 0.0);
            for (j, v) in raw.iter().enumerate().take(hi + 1).skip(lo) {
                if let Some(v) = v {
                    let wj = weights[i.abs_diff(j)];
                    s += wj * v;
                    w += wj;
                }
            }
            Some(s / w)
        })
        .collect()
}
