//! The working behind a statistic: the numbers it was computed from.
//!
//! [`Evaluation::work`] computes one statistic with the same accumulators
//! and the same formulas as [`Evaluation::statistics`], so its value is the
//! same number, and keeps what went into it: event counts, sums, the two
//! events a median lies between. The app shows these as the statistic's
//! math.

use std::collections::BTreeMap;

use crate::error::GateError;
use crate::gate::{ParameterId, Scales};
use crate::scale::BIEX_CHANNELS;
use crate::source::EventSource;
use crate::stats::{Group, ROBUST_HIGH, ROBUST_LOW, Ranked, StatRequest, Statistic, ranked};
use crate::tree::{CHUNK_EVENTS, Evaluation, GatingTree, PopulationId};

/// A statistic with the numbers behind it.
#[derive(Debug, Clone, PartialEq)]
pub struct StatWork {
    /// The statistic, equal to what [`Evaluation::statistics`] gives.
    pub value: Option<f64>,
    /// Events in the population.
    pub events: u64,
    /// Events of the population whose value is not a number. A statistic
    /// of a parameter leaves them out.
    pub left_out: u64,
    /// What the value was computed from.
    pub work: Work,
}

/// What a statistic was computed from, by kind of statistic. A part is
/// `None` when the population has no events to compute it from.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Work {
    /// A count: the events left at each step of the gating, from all the
    /// events of the sample (`None`) down to the population.
    Count {
        /// The populations from the top, with their counts.
        chain: Vec<(Option<PopulationId>, u64)>,
    },
    /// A frequency: `100 * events / whole`.
    Frequency {
        /// The population it is a percentage of (`None` for all the events
        /// of the sample) and its count. Nothing when there is no such
        /// population: all events have no parent.
        whole: Option<(Option<PopulationId>, u64)>,
    },
    /// A mean, a standard deviation or a coefficient of variation.
    Moments(Moments),
    /// FlowJo's geometric mean on a biexponential scale.
    ChannelMean(Option<ChannelMean>),
    /// The textbook geometric mean, `exp(log_sum / positive)`.
    LogMean {
        /// Events above zero, the only ones that have a logarithm.
        positive: u64,
        /// The sum of their natural logarithms.
        log_sum: f64,
    },
    /// A median or another percentile.
    Percentile(Option<Ranked>),
    /// The middle of the fullest bin of the scale.
    Mode {
        /// How many bins the scale is divided into.
        bins: usize,
        /// The fullest one.
        fullest: Option<Fullest>,
    },
    /// A robust standard deviation, or a robust coefficient of variation.
    Robust {
        /// The 15.87th percentile.
        low: Option<Ranked>,
        /// The 84.13th percentile.
        high: Option<Ranked>,
        /// The median.
        median: Option<Ranked>,
    },
    /// A median absolute deviation, or the same as a percentage.
    Deviation {
        /// The median of the values.
        median: Option<Ranked>,
        /// The median of their distances from it.
        distance: Option<Ranked>,
    },
}

/// The sums behind a mean and a standard deviation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moments {
    /// Events counted.
    pub events: u64,
    /// The sum of their values.
    pub sum: f64,
    /// Their mean. It is kept as a running mean, so its last digits can
    /// differ from `sum / events`.
    pub mean: f64,
    /// The sum of the squared distances from the mean.
    pub squares: f64,
}

/// The steps of FlowJo's geometric mean on a biexponential scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChannelMean {
    /// Events counted.
    pub events: u64,
    /// The sum of the events' whole channels, 0 to 4095.
    pub channel_sum: u64,
    /// `channel_sum / events`, in single precision.
    pub mean_channel: f64,
    /// The whole channel at or below the mean channel.
    pub channel: u64,
    /// The data value where that channel begins.
    pub low: f64,
    /// The data value where the next channel begins.
    pub high: f64,
    /// The value between them, rounded to single precision. From 100,000 up
    /// the statistic is this number as FlowJo stores it: see
    /// [`flowjo_stored_value`](crate::flowjo_stored_value).
    pub single: f64,
}

/// The fullest bin of a histogram.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fullest {
    /// The bin, counted from 0.
    pub bin: usize,
    /// Its events.
    pub events: u64,
}

/// A sum that keeps the digits a plain running sum drops (Neumaier's).
#[derive(Default)]
struct Sum {
    sum: f64,
    lost: f64,
}

impl Sum {
    fn add(&mut self, value: f64) {
        let next = self.sum + value;
        self.lost += if self.sum.abs() >= value.abs() {
            (self.sum - next) + value
        } else {
            (value - next) + self.sum
        };
        self.sum = next;
    }

    fn total(&self) -> f64 {
        self.sum + self.lost
    }
}

impl Evaluation {
    /// One statistic with the numbers behind it.
    ///
    /// `tree`, `scales` and `source` must be the ones the evaluation was
    /// made from. A statistic of a parameter copies the population's
    /// values, 8 bytes per event.
    pub fn work<S: EventSource + ?Sized>(
        &self,
        tree: &GatingTree,
        scales: &Scales,
        source: &mut S,
        request: StatRequest,
    ) -> Result<StatWork, GateError> {
        self.check(tree, source)?;
        let position = |id: PopulationId| tree.position(id).ok_or(GateError::UnknownPopulation(id));
        let at = request.population.map(position).transpose()?;
        let count = |id: Option<PopulationId>| -> Result<u64, GateError> {
            Ok(match id {
                Some(id) => self.counts[position(id)?],
                None => self.events as u64,
            })
        };
        let parent = |id: PopulationId| tree.get(id).and_then(|population| population.parent);
        let events = count(request.population)?;

        let Some(parameter) = request.statistic.parameter() else {
            let whole = match request.statistic {
                Statistic::FreqOfTotal => Some(None),
                Statistic::FreqOfParent => request.population.map(parent),
                Statistic::FreqOfGrandparent => request.population.and_then(parent).map(parent),
                Statistic::FreqOf(other) => Some(Some(other)),
                _ => {
                    let mut chain = Vec::new();
                    let mut above = request.population;
                    while let Some(id) = above {
                        chain.push((Some(id), count(Some(id))?));
                        above = parent(id);
                    }
                    chain.push((None, count(None)?));
                    chain.reverse();
                    return Ok(StatWork {
                        value: Some(events as f64),
                        events,
                        left_out: 0,
                        work: Work::Count { chain },
                    });
                }
            };
            let whole = whole.map(|id| Ok((id, count(id)?))).transpose()?;
            return Ok(StatWork {
                value: whole
                    .filter(|(_, whole)| *whole != 0)
                    .map(|(_, whole)| 100.0 * events as f64 / whole as f64),
                events,
                left_out: 0,
                work: Work::Frequency { whole },
            });
        };

        // The same accumulators as in `statistics`, for one statistic. The
        // values are collected too, for the plain sum behind a mean.
        let mut group = Group::new(at, parameter, events);
        group.need(request.statistic, scales)?;
        group.streaming = group.streams();
        group.collecting = group.ordered || group.moments;
        let mut groups = [group];
        let mut values = vec![0.0_f64; self.events.min(CHUNK_EVENTS)];
        let by_parameter: BTreeMap<ParameterId, Vec<usize>> = [(parameter, vec![0])].into();
        self.feed(source, &by_parameter, &mut groups, &mut values)?;
        let [mut group] = groups;
        let left_out = group.left_out;
        let (value, work) = finished(&mut group, request.statistic);
        Ok(StatWork {
            value,
            events,
            left_out,
            work,
        })
    }
}

/// The statistic of a group that has every event, and what is behind it.
fn finished(group: &mut Group, statistic: Statistic) -> (Option<f64>, Work) {
    use Statistic::*;
    match statistic {
        GeometricMean(_) => {
            let work = match &group.channels {
                Some(table) => Work::ChannelMean((group.channel_n > 0).then(|| {
                    let mean = f64::from(group.channel_sum as f32 / group.channel_n as f32);
                    let channel = (mean.floor() as usize).min(BIEX_CHANNELS - 1);
                    ChannelMean {
                        events: group.channel_n,
                        channel_sum: group.channel_sum,
                        mean_channel: mean,
                        channel: channel as u64,
                        low: table.values()[channel],
                        high: table.values()[channel + 1],
                        single: f64::from(table.value_at(mean) as f32),
                    }
                })),
                None => Work::LogMean {
                    positive: group.positive,
                    log_sum: group.log_sum,
                },
            };
            (group.streamed_statistic(statistic), work)
        }
        Mode(_) => {
            let bins = group.histogram.as_ref().map_or(&[][..], |(_, bins)| bins);
            let fullest = bins.iter().copied().max().filter(|most| *most > 0);
            let work = Work::Mode {
                bins: bins.len(),
                fullest: fullest.and_then(|events| {
                    let bin = bins.iter().position(|count| *count == events)?;
                    Some(Fullest { bin, events })
                }),
            };
            (group.streamed_statistic(statistic), work)
        }
        Mean(_) | Sd(_) | Cv(_) => {
            let mut sum = Sum::default();
            group.sorted.iter().for_each(|value| sum.add(*value));
            let work = Work::Moments(Moments {
                events: group.n,
                sum: sum.total(),
                mean: group.mean,
                squares: group.squares,
            });
            (group.streamed_statistic(statistic), work)
        }
        MedianAbsDev(_) | MedianAbsDevPercent(_) => {
            group.sort();
            let median = ranked(&group.sorted, 50.0);
            let both = group.median_abs_dev();
            // The sorted values are the distances from here on.
            let distance = ranked(&group.sorted, 50.0);
            let value = match statistic {
                MedianAbsDev(_) => both.map(|(mad, _)| mad),
                _ => both.and_then(|(mad, median)| (median != 0.0).then(|| 100.0 * mad / median)),
            };
            (value, Work::Deviation { median, distance })
        }
        _ => {
            group.sort();
            let at = |percent| ranked(&group.sorted, percent);
            let work = match statistic {
                Percentile(_, percent) => Work::Percentile(at(percent)),
                RobustSd(_) | RobustCv(_) => Work::Robust {
                    low: at(ROBUST_LOW),
                    high: at(ROBUST_HIGH),
                    median: at(50.0),
                },
                _ => Work::Percentile(at(50.0)),
            };
            (group.ordered_statistic(statistic), work)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gate::{Gate, Interval};
    use crate::scale::{BiexSettings, Scale};
    use crate::source::Columns;
    use crate::tree::{Population, Rule};

    /// 5,003 events from a small generator, one of them not a number, with
    /// a gate that keeps about half and one inside it that keeps none.
    fn sample() -> (GatingTree, Scales, Columns) {
        let mut state = 7_u64;
        let mut next = move || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 40) as f64 / (1_u64 << 24) as f64
        };
        let mut first: Vec<f64> = (0..5_003).map(|_| next() * next() * 60_000.0 - 900.0).collect();
        first[17] = f64::NAN;
        let second: Vec<f64> = (0..5_003).map(|_| next() * 1_000.0).collect();
        let mut scales = Scales::new();
        let biex = BiexSettings {
            pos: 4.5,
            neg: 0.0,
            width_basis: -10.0,
            max_range: 262_144.0,
        };
        scales.set(0, Scale::biex(biex).unwrap());
        scales.set(1, Scale::linear(0.0, 1_000.0).unwrap());
        let range = |id, name: &str, parent: Option<u64>, min, max| Population {
            id: PopulationId(id),
            name: name.into(),
            parent: parent.map(PopulationId),
            rule: Rule::Gate(Gate::range(1, Interval::closed(min, max))),
        };
        let mut tree = GatingTree::new();
        for population in [
            range(1, "Half", None, 0.0, 500.0),
            range(2, "Quarter", Some(1), 0.0, 250.0),
            range(3, "None", Some(1), 800.0, 900.0),
        ] {
            tree.insert(population).unwrap();
        }
        (tree, scales, Columns::new(vec![first, second]).unwrap())
    }

    fn every_statistic() -> Vec<Statistic> {
        use Statistic::*;
        let mut all = vec![
            Count,
            FreqOfParent,
            FreqOfGrandparent,
            FreqOfTotal,
            FreqOf(PopulationId(1)),
        ];
        for p in [0, 1] {
            all.extend([
                Mean(p),
                GeometricMean(p),
                Median(p),
                Percentile(p, 0.0),
                Percentile(p, 33.3),
                Percentile(p, 100.0),
                Mode(p),
                Sd(p),
                Cv(p),
                RobustSd(p),
                RobustCv(p),
                MedianAbsDev(p),
                MedianAbsDevPercent(p),
            ]);
        }
        all
    }

    /// The statistic worked out again from the shown numbers alone, the way
    /// a person would.
    fn by_hand(work: &StatWork, statistic: Statistic) -> Option<f64> {
        let between = |at: &Ranked| {
            let rank = (at.events - 1) as f64 * at.percent / 100.0;
            at.low + (rank - rank.floor()) * (at.high - at.low)
        };
        match &work.work {
            Work::Count { chain } => chain.last().map(|(_, count)| *count as f64),
            Work::Frequency { whole } => {
                let (_, whole) = (*whole)?;
                (whole > 0).then(|| 100.0 * work.events as f64 / whole as f64)
            }
            Work::Moments(m) => {
                let mean = (m.events > 0).then(|| m.sum / m.events as f64)?;
                let sd = || (m.events > 1).then(|| (m.squares / (m.events - 1) as f64).sqrt());
                match statistic {
                    Statistic::Mean(_) => Some(mean),
                    Statistic::Sd(_) => sd(),
                    _ => Some(100.0 * sd()? / mean),
                }
            }
            Work::ChannelMean(mean) => mean.map(|m| {
                let channel = f64::from(m.channel_sum as f32 / m.events as f32);
                assert_eq!(channel, m.mean_channel);
                let value = m.low + (channel - m.channel as f64) * (m.high - m.low);
                crate::flowjo_stored_value(value as f32)
            }),
            Work::LogMean { positive, log_sum } => {
                (*positive > 0).then(|| (log_sum / *positive as f64).exp())
            }
            Work::Percentile(at) => at.as_ref().map(between),
            Work::Mode { .. } => work.value,
            Work::Robust { low, high, median } => {
                let sd = (between(high.as_ref()?) - between(low.as_ref()?)) / 2.0;
                match statistic {
                    Statistic::RobustSd(_) => Some(sd),
                    _ => Some(100.0 * sd / between(median.as_ref()?)),
                }
            }
            Work::Deviation { median, distance } => {
                let mad = between(distance.as_ref()?);
                match statistic {
                    Statistic::MedianAbsDev(_) => Some(mad),
                    _ => Some(100.0 * mad / between(median.as_ref()?)),
                }
            }
        }
    }

    #[test]
    fn the_work_gives_the_statistic_and_can_be_redone_by_hand() {
        let (tree, scales, mut columns) = sample();
        let held = tree.evaluate(&scales, &mut columns).unwrap();
        for population in [None, Some(1), Some(2), Some(3)] {
            for statistic in every_statistic() {
                let request = StatRequest {
                    population: population.map(PopulationId),
                    statistic,
                };
                let want = held.statistics(&tree, &scales, &mut columns, &[request]).unwrap()[0];
                let got = held.work(&tree, &scales, &mut columns, request).unwrap();
                assert_eq!(got.value, want, "{population:?} {statistic:?}");
                let hand = by_hand(&got, statistic);
                assert_eq!(hand.is_some(), want.is_some(), "{population:?} {statistic:?}");
                if let (Some(hand), Some(want)) = (hand, want) {
                    let off = (hand - want).abs();
                    assert!(
                        off <= 1e-12 * want.abs(),
                        "{population:?} {statistic:?}: {hand} for {want}"
                    );
                }
            }
        }
    }

    #[test]
    fn what_is_behind_a_number_is_said() {
        let (tree, scales, mut columns) = sample();
        let held = tree.evaluate(&scales, &mut columns).unwrap();
        let mut work = |population: Option<u64>, statistic| {
            let request = StatRequest {
                population: population.map(PopulationId),
                statistic,
            };
            held.work(&tree, &scales, &mut columns, request).unwrap()
        };
        // The count goes through every population above.
        let Work::Count { chain } = work(Some(2), Statistic::Count).work else {
            panic!("not a count");
        };
        let ids: Vec<Option<u64>> = chain.iter().map(|(id, _)| id.map(|id| id.0)).collect();
        assert_eq!(ids, [None, Some(1), Some(2)]);
        assert_eq!(chain[0].1, 5_003);
        // A frequency names what it is a share of.
        let whole = |work: StatWork| match work.work {
            Work::Frequency { whole } => whole,
            other => panic!("not a frequency: {other:?}"),
        };
        assert_eq!(whole(work(None, Statistic::FreqOfParent)), None);
        assert_eq!(whole(work(Some(1), Statistic::FreqOfGrandparent)), None);
        assert_eq!(whole(work(Some(1), Statistic::FreqOfParent)), Some((None, 5_003)));
        assert_eq!(
            whole(work(Some(2), Statistic::FreqOfGrandparent)),
            Some((None, 5_003))
        );
        // The value that is not a number is counted once, whatever the passes.
        for statistic in [Statistic::Mean(0), Statistic::Median(0), Statistic::Mode(0)] {
            let got = work(None, statistic);
            assert_eq!((got.events, got.left_out), (5_003, 1), "{statistic:?}");
        }
    }
}
