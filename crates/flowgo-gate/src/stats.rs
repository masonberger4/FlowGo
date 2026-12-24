//! Statistics of populations.
//!
//! # What matches FlowJo, and what is not yet known to
//!
//! Checked against the values FlowJo 10.10.1 stored in real workspaces:
//!
//! * [`Statistic::Count`] and the four frequencies, which follow from the
//!   counts.
//! * [`Statistic::GeometricMean`] of a parameter on a biexponential scale.
//!   FlowJo does not compute `exp(mean(ln x))`. It averages the events'
//!   integer channels in its 4096-channel table and maps the average back to
//!   a data value. The result depends on the parameter's scale settings.
//!   FlowJo does this in single precision, and the engine follows it step
//!   for step, so the result is the number FlowJo stores, digit for digit:
//!
//!   1. The channels are added up exactly.
//!   2. The sum and the event count are each rounded to single precision
//!      and divided in single precision. This is the mean channel.
//!   3. The mean channel is mapped to a data value by linear interpolation
//!      in the table, in double precision, and the value is rounded to
//!      single precision.
//!   4. That value is kept the way FlowJo keeps a single-precision
//!      statistic ([`flowjo_stored_value`]), which changes it slightly from
//!      100,000 up.
//!
//! Not yet checked, because no workspace on hand stores them: every other
//! statistic. They are computed from the exact event values with the
//! textbook definitions given on each variant. FlowJo's documentation says
//! most of its statistics are computed on binned values, so FlowJo's numbers
//! may differ from these by up to about one display channel, a quarter of a
//! percent on a biexponential scale.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::error::GateError;
use crate::gate::{ParameterId, Scales};
use crate::mask::full_word;
use crate::scale::{BiexTable, Binner, FLOWJO_RESOLUTION, NO_BIN, Scale};
use crate::source::EventSource;
use crate::tree::{CHUNK_EVENTS, Evaluation, GatingTree, PopulationId};

/// A statistic of one population.
///
/// Frequencies are percentages. A statistic that does not exist, such as
/// the mean of an empty population or the frequency of a population whose
/// parent is empty, is reported as `None`, which FlowJo shows as "n/a".
/// Events whose value is NaN are left out of every value statistic.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum Statistic {
    /// The number of events in the population.
    Count,
    /// The population's events as a percentage of its parent's.
    FreqOfParent,
    /// The population's events as a percentage of its parent's parent's.
    FreqOfGrandparent,
    /// The population's events as a percentage of all events in the sample.
    FreqOfTotal,
    /// The population's events as a percentage of another population's,
    /// normally one of its ancestors.
    FreqOf(PopulationId),
    /// The arithmetic mean.
    Mean(ParameterId),
    /// FlowJo's geometric mean. On a biexponential scale it is the mean in
    /// channel space described in the module documentation, equal to the
    /// number FlowJo stores. On any other scale it is `exp(mean(ln x))` over
    /// the events above zero, which is not yet checked against FlowJo.
    GeometricMean(ParameterId),
    /// The 50th percentile.
    Median(ParameterId),
    /// The value below which this percentage of the events fall, with linear
    /// interpolation between the two nearest events. The percentage must be
    /// from 0 to 100.
    Percentile(ParameterId, f64),
    /// The middle of the fullest of the 256 bins of the parameter's scale:
    /// the peak of its histogram. Ties go to the lowest bin.
    Mode(ParameterId),
    /// The standard deviation, with `n - 1` in the denominator.
    Sd(ParameterId),
    /// The coefficient of variation in percent: `100 * SD / mean`.
    Cv(ParameterId),
    /// FlowJo's robust standard deviation: half the distance from the
    /// 15.87th to the 84.13th percentile.
    RobustSd(ParameterId),
    /// FlowJo's robust coefficient of variation in percent: `100 * robust SD
    /// / median`.
    RobustCv(ParameterId),
    /// The median of the events' absolute distances from the median.
    MedianAbsDev(ParameterId),
    /// The median absolute deviation as a percentage of the median.
    MedianAbsDevPercent(ParameterId),
}

impl Statistic {
    pub(crate) fn parameter(&self) -> Option<ParameterId> {
        use Statistic::*;
        match *self {
            Count | FreqOfParent | FreqOfGrandparent | FreqOfTotal | FreqOf(_) => None,
            Mean(p)
            | GeometricMean(p)
            | Median(p)
            | Percentile(p, _)
            | Mode(p)
            | Sd(p)
            | Cv(p)
            | RobustSd(p)
            | RobustCv(p)
            | MedianAbsDev(p)
            | MedianAbsDevPercent(p) => Some(p),
        }
    }

    /// Whether the statistic needs the population's values in sorted order.
    fn is_ordered(&self) -> bool {
        use Statistic::*;
        matches!(
            self,
            Median(_) | Percentile(..) | RobustSd(_) | RobustCv(_) | MedianAbsDev(_) | MedianAbsDevPercent(_)
        )
    }
}

/// A statistic to compute: which one, and of which population.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StatRequest {
    /// The population, or `None` for all the events of the sample.
    pub population: Option<PopulationId>,
    /// The statistic.
    pub statistic: Statistic,
}

impl StatRequest {
    /// A statistic of a population.
    pub fn of(population: PopulationId, statistic: Statistic) -> StatRequest {
        StatRequest {
            population: Some(population),
            statistic,
        }
    }

    /// A statistic of all the events of the sample.
    pub fn of_sample(statistic: Statistic) -> StatRequest {
        StatRequest {
            population: None,
            statistic,
        }
    }
}

/// Limits on the work of [`Evaluation::statistics_with`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatOptions {
    /// The most memory to spend at once on copies of event values, in bytes.
    ///
    /// Medians and the other percentile statistics need a population's
    /// values in order, 8 bytes per event. When several are asked for, they
    /// are computed a few at a time over extra passes so that the copies
    /// stay under this limit. One population larger than the limit is still
    /// computed, on its own.
    pub scratch_bytes: usize,
}

impl Default for StatOptions {
    /// 64 MiB: every percentile statistic of an 8-million-event population
    /// in one pass.
    fn default() -> StatOptions {
        StatOptions {
            scratch_bytes: 64 << 20,
        }
    }
}

impl Evaluation {
    /// Computes statistics of the evaluated populations, in request order.
    ///
    /// `tree`, `scales` and `source` must be the ones the evaluation was
    /// made from. See [`statistics_with`](Self::statistics_with).
    pub fn statistics<S: EventSource + ?Sized>(
        &self,
        tree: &GatingTree,
        scales: &Scales,
        source: &mut S,
        requests: &[StatRequest],
    ) -> Result<Vec<Option<f64>>, GateError> {
        self.statistics_with(tree, scales, source, requests, StatOptions::default())
    }

    /// Computes statistics of the evaluated populations, in request order.
    ///
    /// Counts and frequencies come straight from the evaluation. Means,
    /// deviations, geometric means and modes of every population are
    /// accumulated together in one pass over the sample, reading only the
    /// parameters asked about. Percentile statistics copy the population's
    /// values, within [`StatOptions::scratch_bytes`].
    pub fn statistics_with<S: EventSource + ?Sized>(
        &self,
        tree: &GatingTree,
        scales: &Scales,
        source: &mut S,
        requests: &[StatRequest],
        options: StatOptions,
    ) -> Result<Vec<Option<f64>>, GateError> {
        self.check(tree, source)?;
        let position = |id: PopulationId| tree.position(id).ok_or(GateError::UnknownPopulation(id));
        let parent_of = |at: usize| -> Result<Option<usize>, GateError> {
            tree.populations()[at].parent.map(position).transpose()
        };
        let count_of = |at: Option<usize>| at.map_or(self.events as u64, |at| self.counts[at]);
        let percent = |part: u64, whole: u64| (whole != 0).then(|| 100.0 * part as f64 / whole as f64);

        // Counts and frequencies are answered here. Everything else joins
        // the group of its population and parameter.
        let mut results = vec![None; requests.len()];
        let mut groups: Vec<Group> = Vec::new();
        let mut group_of: BTreeMap<(Option<usize>, ParameterId), usize> = BTreeMap::new();
        let mut pending: Vec<(usize, usize)> = Vec::new();
        for (r, request) in requests.iter().enumerate() {
            let at = request.population.map(position).transpose()?;
            let count = count_of(at);
            results[r] = match request.statistic {
                Statistic::Count => Some(count as f64),
                Statistic::FreqOfTotal => percent(count, self.events as u64),
                Statistic::FreqOfParent => match at {
                    Some(at) => percent(count, count_of(parent_of(at)?)),
                    None => None,
                },
                Statistic::FreqOfGrandparent => match at.map(parent_of).transpose()?.flatten() {
                    Some(parent) => percent(count, count_of(parent_of(parent)?)),
                    None => None,
                },
                Statistic::FreqOf(other) => percent(count, self.counts[position(other)?]),
                statistic => {
                    let Some(parameter) = statistic.parameter() else {
                        continue;
                    };
                    let g = *group_of.entry((at, parameter)).or_insert_with(|| {
                        groups.push(Group::new(at, parameter, count));
                        groups.len() - 1
                    });
                    groups[g].need(statistic, scales)?;
                    pending.push((r, g));
                    None
                }
            };
        }
        if groups.is_empty() {
            return Ok(results);
        }

        // Share the passes out: everything that streams goes in the first,
        // and the copies of values are spread so each pass fits the limit.
        let mut passes = 1;
        let mut used = 0_usize;
        for group in groups.iter_mut().filter(|g| g.ordered) {
            let bytes = usize::try_from(group.members)
                .unwrap_or(usize::MAX)
                .saturating_mul(8);
            if used != 0 && used.saturating_add(bytes) > options.scratch_bytes {
                passes += 1;
                used = 0;
            }
            used = used.saturating_add(bytes);
            group.ordered_pass = passes - 1;
        }

        let mut values = vec![0.0_f64; self.events.min(CHUNK_EVENTS)];
        for pass in 0..passes {
            let mut by_parameter: BTreeMap<ParameterId, Vec<usize>> = BTreeMap::new();
            for (g, group) in groups.iter_mut().enumerate() {
                group.streaming = pass == 0 && group.streams();
                group.collecting = group.ordered && group.ordered_pass == pass;
                if group.collecting {
                    // `members` counts NaN values too, so this never grows.
                    group.sorted = Vec::with_capacity(usize::try_from(group.members).unwrap_or(0));
                }
                if group.streaming || group.collecting {
                    by_parameter.entry(group.parameter).or_default().push(g);
                }
            }

            self.feed(source, &by_parameter, &mut groups, &mut values)?;

            for (r, g) in &pending {
                let group = &mut groups[*g];
                let statistic = requests[*r].statistic;
                if statistic.is_ordered() && group.collecting {
                    group.sort();
                    results[*r] = group.ordered_statistic(statistic);
                }
            }
            // The absolute deviations overwrite the sorted values, so they go last.
            for (r, g) in &pending {
                let group = &mut groups[*g];
                if group.collecting {
                    match requests[*r].statistic {
                        Statistic::MedianAbsDev(_) => {
                            results[*r] = group.median_abs_dev().map(|(mad, _)| mad)
                        }
                        Statistic::MedianAbsDevPercent(_) => {
                            results[*r] = group
                                .median_abs_dev()
                                .and_then(|(mad, median)| (median != 0.0).then(|| 100.0 * mad / median));
                        }
                        _ => {}
                    }
                }
            }
            for group in groups.iter_mut().filter(|g| g.collecting) {
                group.sorted = Vec::new();
                group.is_sorted = false;
                group.deviations = None;
            }
        }

        for (r, g) in &pending {
            let statistic = requests[*r].statistic;
            if !statistic.is_ordered() {
                results[*r] = groups[*g].streamed_statistic(statistic);
            }
        }
        Ok(results)
    }

    /// Refuses a tree or a source other than the ones evaluated.
    pub(crate) fn check<S: EventSource + ?Sized>(
        &self,
        tree: &GatingTree,
        source: &S,
    ) -> Result<(), GateError> {
        let same = self.ids.len() == tree.len()
            && tree
                .populations()
                .iter()
                .zip(&self.ids)
                .all(|(p, id)| p.id == *id)
            && source.event_count() == self.events as u64;
        same.then_some(()).ok_or(GateError::StaleEvaluation)
    }

    /// One pass over the sample: hands every event of each group's
    /// population to the group. `by_parameter` lists the groups to feed by
    /// the parameter they read, and `values` holds one chunk of events.
    pub(crate) fn feed<S: EventSource + ?Sized>(
        &self,
        source: &mut S,
        by_parameter: &BTreeMap<ParameterId, Vec<usize>>,
        groups: &mut [Group],
        values: &mut [f64],
    ) -> Result<(), GateError> {
        let mut start = 0;
        while start < self.events {
            let len = (self.events - start).min(CHUNK_EVENTS);
            let values = &mut values[..len];
            let first_word = start / 64;
            for (parameter, users) in by_parameter {
                source
                    .read(*parameter, start as u64, values)
                    .map_err(GateError::Source)?;
                for g in users {
                    let group = &mut groups[*g];
                    for w in 0..len.div_ceil(64) {
                        let mut left = match group.population {
                            Some(at) => self.masks[at].words()[first_word + w],
                            None => full_word(first_word + w, self.events),
                        };
                        while left != 0 {
                            let bit = left.trailing_zeros() as usize;
                            left &= left - 1;
                            group.add(values[w * 64 + bit]);
                        }
                    }
                }
            }
            start += len;
        }
        Ok(())
    }
}

/// Everything asked about one parameter of one population.
pub(crate) struct Group {
    population: Option<usize>,
    parameter: ParameterId,
    /// Events in the population.
    members: u64,
    /// Values that are not numbers, which every statistic leaves out.
    pub(crate) left_out: u64,

    // What to accumulate.
    pub(crate) moments: bool,
    logs: bool,
    pub(crate) channels: Option<Arc<BiexTable>>,
    pub(crate) histogram: Option<(Binner, Vec<u64>)>,
    pub(crate) ordered: bool,
    ordered_pass: usize,

    // What the current pass does.
    pub(crate) streaming: bool,
    pub(crate) collecting: bool,

    // Welford's running mean and sum of squared deviations.
    pub(crate) n: u64,
    pub(crate) mean: f64,
    pub(crate) squares: f64,
    // For the textbook geometric mean.
    pub(crate) positive: u64,
    pub(crate) log_sum: f64,
    // For FlowJo's geometric mean on a biexponential scale.
    pub(crate) channel_n: u64,
    pub(crate) channel_sum: u64,
    // For percentiles.
    pub(crate) sorted: Vec<f64>,
    is_sorted: bool,
    /// The median absolute deviation and the median, once computed.
    deviations: Option<Option<(f64, f64)>>,
}

impl Group {
    pub(crate) fn new(population: Option<usize>, parameter: ParameterId, members: u64) -> Group {
        Group {
            population,
            parameter,
            members,
            left_out: 0,
            moments: false,
            logs: false,
            channels: None,
            histogram: None,
            ordered: false,
            ordered_pass: 0,
            streaming: false,
            collecting: false,
            n: 0,
            mean: 0.0,
            squares: 0.0,
            positive: 0,
            log_sum: 0.0,
            channel_n: 0,
            channel_sum: 0,
            sorted: Vec::new(),
            is_sorted: false,
            deviations: None,
        }
    }

    /// Notes what a statistic needs accumulated.
    pub(crate) fn need(&mut self, statistic: Statistic, scales: &Scales) -> Result<(), GateError> {
        match statistic {
            Statistic::Mean(_) | Statistic::Sd(_) | Statistic::Cv(_) => self.moments = true,
            Statistic::GeometricMean(parameter) => match scales.get(parameter) {
                Some(Scale::Biex(table)) => self.channels = Some(Arc::clone(table)),
                _ => self.logs = true,
            },
            Statistic::Mode(parameter) => {
                if self.histogram.is_none() {
                    let binner = scales.binner(parameter, FLOWJO_RESOLUTION)?;
                    let bins = vec![0; binner.resolution()];
                    self.histogram = Some((binner, bins));
                }
            }
            _ => self.ordered = true,
        }
        Ok(())
    }

    pub(crate) fn streams(&self) -> bool {
        self.moments || self.logs || self.channels.is_some() || self.histogram.is_some()
    }

    #[inline]
    fn add(&mut self, value: f64) {
        if value.is_nan() {
            self.left_out += 1;
            return;
        }
        if self.streaming {
            if self.moments {
                self.n += 1;
                let delta = value - self.mean;
                self.mean += delta / self.n as f64;
                self.squares += delta * (value - self.mean);
            }
            if self.logs && value > 0.0 {
                self.positive += 1;
                self.log_sum += value.ln();
            }
            if let Some(table) = &self.channels {
                self.channel_n += 1;
                self.channel_sum += u64::from(table.channel(value));
            }
            if let Some((binner, bins)) = &mut self.histogram {
                let bin = binner.event_bin(value);
                if bin != NO_BIN {
                    bins[usize::from(bin)] += 1;
                }
            }
        }
        if self.collecting {
            self.sorted.push(value);
        }
    }

    pub(crate) fn streamed_statistic(&self, statistic: Statistic) -> Option<f64> {
        let sd = || (self.n > 1).then(|| (self.squares / (self.n - 1) as f64).sqrt());
        match statistic {
            Statistic::Mean(_) => (self.n > 0).then_some(self.mean),
            Statistic::Sd(_) => sd(),
            Statistic::Cv(_) => sd().and_then(|sd| (self.mean != 0.0).then(|| 100.0 * sd / self.mean)),
            Statistic::GeometricMean(_) => match &self.channels {
                Some(table) => {
                    (self.channel_n > 0).then(|| biex_geometric_mean(table, self.channel_sum, self.channel_n))
                }
                None => (self.positive > 0).then(|| (self.log_sum / self.positive as f64).exp()),
            },
            Statistic::Mode(_) => {
                let (binner, bins) = self.histogram.as_ref()?;
                let fullest = bins.iter().copied().max().filter(|most| *most > 0)?;
                let bin = bins.iter().position(|count| *count == fullest)?;
                Some(binner.bin_value(bin))
            }
            _ => None,
        }
    }

    pub(crate) fn sort(&mut self) {
        if !self.is_sorted {
            self.sorted.sort_unstable_by(f64::total_cmp);
            self.is_sorted = true;
        }
    }

    /// A statistic read off the sorted values. Not the absolute deviations,
    /// which reorder them.
    pub(crate) fn ordered_statistic(&self, statistic: Statistic) -> Option<f64> {
        let values = &self.sorted;
        match statistic {
            Statistic::Median(_) => percentile(values, 50.0),
            Statistic::Percentile(_, percent) => percentile(values, percent),
            Statistic::RobustSd(_) => robust_sd(values),
            Statistic::RobustCv(_) => {
                let median = percentile(values, 50.0)?;
                (median != 0.0).then_some(100.0 * robust_sd(values)? / median)
            }
            _ => None,
        }
    }

    /// The median absolute deviation and the median. Computed once: it
    /// replaces the sorted values with their distances from the median.
    pub(crate) fn median_abs_dev(&mut self) -> Option<(f64, f64)> {
        if let Some(known) = self.deviations {
            return known;
        }
        self.sort();
        let result = percentile(&self.sorted, 50.0).and_then(|median| {
            for value in &mut self.sorted {
                *value = (*value - median).abs();
            }
            self.sorted.sort_unstable_by(f64::total_cmp);
            Some((percentile(&self.sorted, 50.0)?, median))
        });
        self.deviations = Some(result);
        result
    }
}

/// FlowJo's geometric mean on a biexponential scale, from the sum of the
/// events' integer channels and the number of events.
///
/// The order of operations and the precision of each are FlowJo's, as far
/// as its stored values show. Dividing in double precision instead gives a
/// number up to 8 single-precision steps away from FlowJo's.
fn biex_geometric_mean(table: &BiexTable, channel_sum: u64, events: u64) -> f64 {
    // `as` rounds a whole number to the nearest single-precision one. No
    // workspace on hand tells whether FlowJo does the same above 2^24 events.
    let mean_channel = channel_sum as f32 / events as f32;
    let value = table.value_at(f64::from(mean_channel)) as f32;
    flowjo_stored_value(value)
}

/// The significant decimal digits FlowJo keeps of a single-precision
/// statistic from 100,000 up.
const STORED_DIGITS: u32 = 16;

/// The single-precision numbers nearest the powers of ten from 1e5 to 1e38.
const POWERS_OF_TEN: [f32; 34] = [
    1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16, 1e17, 1e18, 1e19, 1e20, 1e21, 1e22,
    1e23, 1e24, 1e25, 1e26, 1e27, 1e28, 1e29, 1e30, 1e31, 1e32, 1e33, 1e34, 1e35, 1e36, 1e37, 1e38,
];

/// The number FlowJo keeps for a statistic it computed in single precision.
///
/// Below 100,000 that is the value itself. From 100,000 up, a FlowJo
/// workspace holds 16 significant decimal digits that are not quite the
/// value's own. They are what comes out of dividing the value by its power
/// of ten in single precision and then taking the digits off one at a time,
/// again in single precision: `digit = floor(m)`, then `m = (m - digit) *
/// 10`. So `232107.5` is stored as `232107.4962615967`, and FlowJo's table
/// export shows that statistic as 232107, where the value itself would
/// round to 232108. This returns the double nearest those digits, which is
/// what reading the workspace back gives.
///
/// Checked against the 48 geometric means from 100,000 to 904,453 that
/// FlowJo 10.10.1 stored in real workspaces: all 48 come out bit for bit.
/// Not checked, because no workspace on hand has such a value: 1,000,000 and
/// above (taken to divide by the value's own power of ten), negative values
/// (taken to mirror positive ones), a tie in the last digit (rounded to
/// even), and whether FlowJo treats statistics other than the geometric
/// mean this way.
///
/// ```
/// use flowgo_gate::flowjo_stored_value;
///
/// assert_eq!(flowjo_stored_value(99_999.99), f64::from(99_999.99_f32));
/// assert_eq!(flowjo_stored_value(232_107.5), 232_107.496_261_596_7);
/// ```
pub fn flowjo_stored_value(value: f32) -> f64 {
    let magnitude = value.abs();
    if !(magnitude >= POWERS_OF_TEN[0] && magnitude.is_finite()) {
        return f64::from(value);
    }
    // The largest power of ten that is not above the value.
    let power = POWERS_OF_TEN.partition_point(|power| *power <= magnitude) - 1;
    let mut mantissa = magnitude / POWERS_OF_TEN[power];
    let mut digits: u64 = 0;
    for _ in 0..STORED_DIGITS {
        // Between 0 and 10, so the cast only drops the fraction.
        let digit = mantissa as u8;
        digits = digits * 10 + u64::from(digit);
        // The subtraction is exact. The product is rounded to single
        // precision, which is where the digits leave the value's own.
        mantissa = (mantissa - f32::from(digit)) * 10.0;
    }
    // What is left decides the last digit, a tie going to the even one.
    if mantissa > 5.0 || (mantissa == 5.0 && digits % 2 == 1) {
        digits += 1;
    }
    // The first digit stands for 10^(power + 5), the last for 15 less. The
    // parse rounds correctly, as reading the workspace does; it cannot fail.
    let exponent = power as i64 + 5 - (i64::from(STORED_DIGITS) - 1);
    let stored = format!("{digits}e{exponent}")
        .parse()
        .unwrap_or_else(|_| f64::from(magnitude));
    f64::copysign(stored, f64::from(value))
}

/// A percentile read off values in order, with what it was read from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ranked {
    /// The percentage of the way through the values, 0 to 100.
    pub percent: f64,
    /// How many values there are.
    pub events: u64,
    /// The place in the order, counted from 0: `(events - 1) * percent /
    /// 100`. It usually falls between two values.
    pub rank: f64,
    /// The value at the place rounded down.
    pub low: f64,
    /// The value after it, or the same value at the very end.
    pub high: f64,
    /// `low + (rank - floor(rank)) * (high - low)`.
    pub value: f64,
}

/// The value at a percentage of the way through sorted values, interpolated
/// between the two nearest.
pub(crate) fn ranked(sorted: &[f64], percent: f64) -> Option<Ranked> {
    if sorted.is_empty() || !(0.0..=100.0).contains(&percent) {
        return None;
    }
    let rank = (sorted.len() - 1) as f64 * percent / 100.0;
    let below = rank.floor() as usize;
    let low = sorted[below];
    let (high, value) = match sorted.get(below + 1) {
        Some(high) => (*high, low + (rank - below as f64) * (high - low)),
        None => (low, low),
    };
    Some(Ranked {
        percent,
        events: sorted.len() as u64,
        rank,
        low,
        high,
        value,
    })
}

fn percentile(sorted: &[f64], percent: f64) -> Option<f64> {
    ranked(sorted, percent).map(|at| at.value)
}

/// The percentiles one standard deviation either side of the median of a
/// normal distribution.
pub(crate) const ROBUST_LOW: f64 = 15.87;
pub(crate) const ROBUST_HIGH: f64 = 84.13;

/// Half the distance between the percentiles one standard deviation either
/// side of the median of a normal distribution.
fn robust_sd(sorted: &[f64]) -> Option<f64> {
    Some((percentile(sorted, ROBUST_HIGH)? - percentile(sorted, ROBUST_LOW)?) / 2.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gate::{Gate, Interval};
    use crate::scale::BiexSettings;
    use crate::source::Columns;
    use crate::tree::{Population, Rule};

    const ID: fn(u64) -> PopulationId = PopulationId;

    fn close(got: Option<f64>, want: f64) {
        let got = got.unwrap_or(f64::NAN);
        assert!(
            (got - want).abs() <= 1e-9 * want.abs().max(1.0),
            "got {got}, want {want}"
        );
    }

    /// Parameter 0 is 1..=1000 on a linear scale. Parameter 1 is a spread of
    /// values on a biexponential scale, some of them negative.
    fn sample() -> (GatingTree, Scales, Columns) {
        let x: Vec<f64> = (1..=1000).map(f64::from).collect();
        let y: Vec<f64> = (1..=1000).map(|i| f64::from(i * i) / 7.0 - 300.0).collect();
        // 4096 bins of one data unit each, so parameter 0 gates on whole numbers.
        let scales = Scales::new().with(0, Scale::linear(0.0, 4096.0).unwrap()).with(
            1,
            Scale::biex(BiexSettings {
                pos: 5.0,
                neg: 0.0,
                width_basis: -100.0,
                max_range: 262_144.0,
            })
            .unwrap(),
        );
        let mut tree = GatingTree::new();
        let range = |lo: f64, hi: f64| Gate::range(0, Interval::closed(lo, hi)).with_resolution(4096);
        tree.add_gate(ID(1), "low half", None, range(1.0, 500.0)).unwrap();
        tree.add_gate(ID(2), "tens", Some(ID(1)), range(11.0, 110.0))
            .unwrap();
        tree.add_gate(ID(3), "nothing", Some(ID(2)), range(900.0, 950.0))
            .unwrap();
        tree.insert(Population {
            id: ID(4),
            name: "under nothing".into(),
            parent: Some(ID(3)),
            rule: Rule::Not(ID(2)),
        })
        .unwrap();
        (tree, scales, Columns::new(vec![x, y]).unwrap())
    }

    fn run(requests: &[StatRequest]) -> Vec<Option<f64>> {
        let (tree, scales, mut source) = sample();
        let evaluation = tree.evaluate(&scales, &mut source).unwrap();
        evaluation
            .statistics(&tree, &scales, &mut source, requests)
            .unwrap()
    }

    #[test]
    fn counts_and_frequencies() {
        use Statistic::*;
        let got = run(&[
            StatRequest::of_sample(Count),
            StatRequest::of(ID(1), Count),
            StatRequest::of(ID(2), Count),
            StatRequest::of(ID(1), FreqOfParent),
            StatRequest::of(ID(2), FreqOfParent),
            StatRequest::of(ID(2), FreqOfGrandparent),
            StatRequest::of(ID(2), FreqOfTotal),
            StatRequest::of(ID(3), FreqOf(ID(1))),
            // No such thing: the sample has no parent, a top population no grandparent.
            StatRequest::of_sample(FreqOfParent),
            StatRequest::of(ID(1), FreqOfGrandparent),
            // An empty parent.
            StatRequest::of(ID(4), FreqOfParent),
            StatRequest::of(ID(4), FreqOfGrandparent),
            StatRequest::of_sample(FreqOfTotal),
        ]);
        let want = [
            Some(1000.0),
            Some(500.0),
            Some(100.0),
            Some(50.0),
            Some(20.0),
            Some(10.0),
            Some(10.0),
            Some(0.0),
            None,
            None,
            None,
            Some(0.0),
            Some(100.0),
        ];
        assert_eq!(got, want);
    }

    #[test]
    fn value_statistics_follow_their_definitions() {
        use Statistic::*;
        // "tens" holds 11..=110 on parameter 0.
        let got = run(&[
            StatRequest::of(ID(2), Mean(0)),
            StatRequest::of(ID(2), Median(0)),
            StatRequest::of(ID(2), Sd(0)),
            StatRequest::of(ID(2), Cv(0)),
            StatRequest::of(ID(2), Percentile(0, 0.0)),
            StatRequest::of(ID(2), Percentile(0, 100.0)),
            StatRequest::of(ID(2), Percentile(0, 25.0)),
            StatRequest::of(ID(2), RobustSd(0)),
            StatRequest::of(ID(2), RobustCv(0)),
            StatRequest::of(ID(2), MedianAbsDev(0)),
            StatRequest::of(ID(2), MedianAbsDevPercent(0)),
            StatRequest::of(ID(2), GeometricMean(0)),
            StatRequest::of(ID(2), Percentile(0, 101.0)),
        ]);
        let n = 100.0_f64;
        let sd = (n * (n + 1.0) / 12.0).sqrt();
        close(got[0], 60.5);
        close(got[1], 60.5);
        close(got[2], sd);
        close(got[3], 100.0 * sd / 60.5);
        close(got[4], 11.0);
        close(got[5], 110.0);
        close(got[6], 11.0 + 99.0 * 0.25);
        let robust = 99.0 * (0.8413 - 0.1587) / 2.0;
        close(got[7], robust);
        close(got[8], 100.0 * robust / 60.5);
        // Distances from 60.5 are 0.5, 0.5, 1.5, 1.5 ... 49.5, 49.5: median 25.
        close(got[9], 25.0);
        close(got[10], 100.0 * 25.0 / 60.5);
        let log_mean = (11..=110).map(|v| f64::from(v).ln()).sum::<f64>() / n;
        close(got[11], log_mean.exp());
        assert_eq!(got[12], None);
    }

    #[test]
    fn empty_populations_have_no_value_statistics() {
        use Statistic::*;
        let got = run(&[
            StatRequest::of(ID(3), Count),
            StatRequest::of(ID(3), Mean(0)),
            StatRequest::of(ID(3), Median(1)),
            StatRequest::of(ID(3), GeometricMean(1)),
            StatRequest::of(ID(3), GeometricMean(0)),
            StatRequest::of(ID(3), Mode(0)),
            StatRequest::of(ID(3), MedianAbsDev(0)),
            StatRequest::of(ID(3), Sd(0)),
        ]);
        assert_eq!(got, [Some(0.0), None, None, None, None, None, None, None]);
    }

    #[test]
    fn biex_geometric_mean_is_the_mean_channel() {
        let (tree, scales, mut source) = sample();
        let evaluation = tree.evaluate(&scales, &mut source).unwrap();
        let request = [StatRequest::of(ID(1), Statistic::GeometricMean(1))];
        let got = evaluation
            .statistics(&tree, &scales, &mut source, &request)
            .unwrap();

        let Some(Scale::Biex(table)) = scales.get(1) else {
            panic!("parameter 1 is biexponential");
        };
        let values: Vec<f64> = (1..=500).map(|i| f64::from(i * i) / 7.0 - 300.0).collect();
        let channels: u64 = values.iter().map(|v| u64::from(table.channel(*v))).sum();
        // Single precision where FlowJo uses it: the division and the result.
        let mean_channel = channels as f32 / 500.0_f32;
        let want = f64::from(table.value_at(f64::from(mean_channel)) as f32);
        assert_eq!(got[0], Some(want));
        // Dividing in double precision gives a nearby but different number.
        let double = table.value_at(channels as f64 / 500.0);
        assert_ne!(want, double);
        assert!((want - double).abs() < 1e-6 * double);
        // It is not the textbook geometric mean, which cannot even take the
        // negative values in.
        let positive: Vec<f64> = values.iter().copied().filter(|v| *v > 0.0).collect();
        let textbook = (positive.iter().map(|v| v.ln()).sum::<f64>() / positive.len() as f64).exp();
        assert!((want - textbook).abs() > 0.01 * textbook);
    }

    #[test]
    fn stored_value_is_the_value_below_100_000() {
        for value in [0.0_f32, 1.5, -3.25, 228.363_48, 8_361.97, 99_999.99, -99_999.99] {
            assert_eq!(flowjo_stored_value(value), f64::from(value));
        }
        assert!(flowjo_stored_value(f32::NAN).is_nan());
        assert_eq!(flowjo_stored_value(f32::INFINITY), f64::INFINITY);
    }

    #[test]
    fn stored_value_is_single_precision_digits_from_100_000() {
        // Whole digits survive the loop.
        assert_eq!(flowjo_stored_value(100_000.0), 100_000.0);
        assert_eq!(flowjo_stored_value(500_000.0), 500_000.0);
        // 232107.5 / 1e5 is 2.3210749626159668 in single precision, and no
        // later step of the loop rounds.
        assert_eq!(flowjo_stored_value(232_107.5), 232_107.496_261_596_7);
        // Mirrored below zero, and the value's own power of ten above 1e6.
        assert_eq!(flowjo_stored_value(-232_107.5), -232_107.496_261_596_7);
        let high = flowjo_stored_value(2_321_075.0);
        assert!((high - 2_321_075.0).abs() < 0.5, "{high}");
        // Never more than a few single-precision steps from the value.
        for i in 0..2000_u16 {
            let value = 1e5_f32 * 1.004_f32.powi(i32::from(i));
            let stored = flowjo_stored_value(value);
            assert!(
                (stored - f64::from(value)).abs() <= 3e-7 * f64::from(value),
                "{value}: {stored}"
            );
        }
    }

    #[test]
    fn mode_is_the_fullest_bin() {
        // 1024 / 256 = 4 data units per bin on parameter 0. Pile events on 402.
        let mut x: Vec<f64> = (1..=1000).map(f64::from).collect();
        x.extend(std::iter::repeat_n(402.0, 50));
        let scales = Scales::new().with(0, Scale::linear(0.0, 1024.0).unwrap());
        let mut source = Columns::new(vec![x]).unwrap();
        let tree = GatingTree::new();
        let evaluation = tree.evaluate(&scales, &mut source).unwrap();
        let request = [StatRequest::of_sample(Statistic::Mode(0))];
        let got = evaluation
            .statistics(&tree, &scales, &mut source, &request)
            .unwrap();
        // 402 rounds to bin 101 (100.5 + 0.5), whose middle is 404.
        assert_eq!(got, [Some(404.0)]);
        // A mode needs the parameter's scale.
        let no_scales = Scales::new();
        assert!(matches!(
            evaluation.statistics(&tree, &no_scales, &mut source, &request),
            Err(GateError::MissingScale(0))
        ));
    }

    #[test]
    fn a_small_scratch_limit_changes_nothing_but_the_passes() {
        use Statistic::*;
        let (tree, scales, mut source) = sample();
        let evaluation = tree.evaluate(&scales, &mut source).unwrap();
        let requests = [
            StatRequest::of(ID(1), Median(0)),
            StatRequest::of(ID(1), Median(1)),
            StatRequest::of(ID(2), MedianAbsDev(1)),
            StatRequest::of(ID(2), Median(1)),
            StatRequest::of_sample(RobustCv(1)),
            StatRequest::of(ID(1), Mean(1)),
            StatRequest::of_sample(Percentile(0, 99.0)),
            StatRequest::of(ID(2), MedianAbsDevPercent(1)),
        ];
        let roomy = evaluation
            .statistics(&tree, &scales, &mut source, &requests)
            .unwrap();
        let tight = StatOptions { scratch_bytes: 1 };
        let squeezed = evaluation
            .statistics_with(&tree, &scales, &mut source, &requests, tight)
            .unwrap();
        assert_eq!(roomy, squeezed);
        assert!(roomy.iter().all(Option::is_some));
        close(roomy[0], 250.5);
    }

    #[test]
    fn nan_values_are_left_out() {
        let x = vec![1.0, f64::NAN, 3.0, f64::NAN, 5.0];
        let scales = Scales::new().with(0, Scale::linear(0.0, 8.0).unwrap());
        let mut source = Columns::new(vec![x]).unwrap();
        let tree = GatingTree::new();
        let evaluation = tree.evaluate(&scales, &mut source).unwrap();
        let requests = [
            StatRequest::of_sample(Statistic::Count),
            StatRequest::of_sample(Statistic::Mean(0)),
            StatRequest::of_sample(Statistic::Median(0)),
        ];
        let got = evaluation
            .statistics(&tree, &scales, &mut source, &requests)
            .unwrap();
        assert_eq!(got, [Some(5.0), Some(3.0), Some(3.0)]);
    }

    #[test]
    fn a_stale_evaluation_is_refused() {
        let (mut tree, scales, mut source) = sample();
        let evaluation = tree.evaluate(&scales, &mut source).unwrap();
        let requests = [StatRequest::of(ID(1), Statistic::Count)];
        tree.remove(ID(4));
        assert!(matches!(
            evaluation.statistics(&tree, &scales, &mut source, &requests),
            Err(GateError::StaleEvaluation)
        ));
        let (tree, _, _) = sample();
        let mut shorter = Columns::new(vec![vec![1.0; 5], vec![1.0; 5]]).unwrap();
        assert!(matches!(
            evaluation.statistics(&tree, &scales, &mut shorter, &requests),
            Err(GateError::StaleEvaluation)
        ));
        let unknown = [StatRequest::of(ID(77), Statistic::Count)];
        assert!(matches!(
            evaluation.statistics(&tree, &scales, &mut source, &unknown),
            Err(GateError::UnknownPopulation(PopulationId(77)))
        ));
    }
}
