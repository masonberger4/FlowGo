//! The peaks of one parameter, gated: calibration beads of a few brightnesses.
//!
//! A tube of calibration beads holds a known number of kinds of bead, about
//! as many of each, that differ only in how bright they are. On their
//! fluorescence they make that many narrow peaks. [`auto_bead_gates`] first
//! outlines the beads on scatter, as [`AutoMethod::Cells`] does for cells,
//! and then puts one range gate on each peak.
//!
//! A gate reaches to the lowest point between its peak and the next one. An
//! outer gate has no next peak on one side: there it reaches as far from its
//! peak as it does on the other side, counted on the axis.
//!
//! What a tube holds is known beforehand, so a histogram that does not show
//! it is an error, never a guess: another number of peaks, or a peak with far
//! fewer events than the others. What fits but is worth a look is in
//! [`BeadGates::checks`].
//!
//! [`AutoMethod::Cells`]: crate::AutoMethod::Cells

use crate::auto::{AutoGate, AutoSample, AutoStep, for_each_event, place, smooth};
use crate::error::GateError;
use crate::gate::{Gate, Interval, ParameterId};
use crate::mask::EventMask;
use crate::scale::{Binner, FLOWJO_RESOLUTION, NO_BIN};
use crate::source::EventSource;

/// Steps of the histogram the peaks are found on, four to a grid step.
const FINE: usize = 4 * FLOWJO_RESOLUTION as usize;
/// Fewer events than this per peak looked for and no gate is placed.
const MIN_EVENTS: u64 = 25;
/// Two peaks are one when the density between them is above this share of the
/// lower one's.
const DIP: f64 = 0.5;
/// A peak with a smaller share of the events is noise.
const SIGNIFICANT: f64 = 0.03;
/// A peak with less than this share of the events of the largest is no bead
/// peak beside it.
const UNLIKE: f64 = 0.25;
/// A peak more than there should be may be left out when it holds less than
/// this share of the events of the smallest one kept.
const LEFT_OUT: f64 = 1.0 / 3.0;
/// Peaks this unequal are worth a look.
const UNEVEN: f64 = 0.5;
/// The density between two peaks, as a share of the lower one's, from which
/// on they are said to overlap.
const OVERLAP: f64 = 0.1;
/// Peaks with fewer events than this are worth a look.
const FEW: u64 = 100;
/// The share of the top peak at one same highest value from which on the
/// detector is taken to be at its limit.
const CEILING: f64 = 0.01;

/// One peak and its gate.
#[derive(Debug, Clone, PartialEq)]
pub struct BeadPeak {
    /// The range gate.
    pub gate: Gate,
    /// Where the peak is highest, in data units.
    pub at: f64,
    /// Events in the gate.
    pub events: u64,
}

/// Why the gates on the peaks are worth a look. Peaks are numbered from 0,
/// the dimmest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum BeadCheck {
    /// The smallest peak has less than half of the events of the largest.
    Uneven {
        /// The smallest peak.
        smallest: usize,
        /// Its events, in percent of the largest peak's.
        percent: u8,
    },
    /// A peak and the next one run into each other.
    Overlap {
        /// The dimmer of the two.
        lower: usize,
        /// The density between them, in percent of the lower peak's.
        percent: u8,
    },
    /// A peak has few events.
    Few {
        /// The peak.
        peak: usize,
    },
    /// Smaller peaks were left out.
    Others {
        /// Their share of the events, in percent.
        percent: u8,
    },
    /// Many of the brightest beads have one same highest value: the detector
    /// was at its limit, so the peak reads too low.
    Ceiling {
        /// Their share of the top peak, in percent.
        percent: u8,
    },
}

/// What [`auto_bead_gates`] found.
#[derive(Debug, Clone, PartialEq)]
pub struct BeadGates {
    /// The gate around the beads on scatter, when one was asked for.
    pub beads: Option<AutoGate>,
    /// Events the peaks were looked for in.
    pub events: u64,
    /// The peaks, dimmest first.
    pub peaks: Vec<BeadPeak>,
    /// Why they are worth a look, when they are.
    pub checks: Vec<BeadCheck>,
}

/// Outlines the beads with `scatter`, unless the sample's parent population
/// holds them already, and gates the `count` peaks they make on `parameter`.
///
/// Fails with [`GateError::AutoGate`], and says what it found, when the
/// events do not make that many peaks of about the same size.
pub fn auto_bead_gates<S: EventSource + ?Sized>(
    scatter: Option<&AutoStep>,
    parameter: ParameterId,
    count: usize,
    sample: &mut AutoSample<'_, S>,
) -> Result<BeadGates, GateError> {
    if count < 2 {
        return Err(GateError::AutoGate("there must be two peaks or more".into()));
    }
    let (beads, inside) = match scatter {
        Some(step) => {
            let parent = sample.parent;
            let (gate, inside) = place(step, std::slice::from_mut(sample), &[parent])?;
            (Some(gate), inside.into_iter().next())
        }
        None => (None, None),
    };
    let parent = inside.as_ref().or(sample.parent);
    let histogram = Histogram::of(parameter, sample, parent)?;
    let (peaks, checks) = histogram.gates(parameter, count)?;
    Ok(BeadGates {
        beads,
        events: histogram.events,
        peaks,
        checks,
    })
}

/// The events of a population on one parameter.
struct Histogram {
    fine: Binner,
    grid: Binner,
    /// Events per step of `fine`, and per step of the grid gates count on.
    counts: Vec<f64>,
    on_grid: Vec<u64>,
    events: u64,
    /// The highest value and the events that have it.
    top: (f64, u64),
}

/// A peak of the histogram, in its steps.
#[derive(Debug, Clone, Copy)]
struct Hill {
    at: usize,
    height: f64,
    events: f64,
}

impl Histogram {
    fn of<S: EventSource + ?Sized>(
        parameter: ParameterId,
        sample: &mut AutoSample<'_, S>,
        parent: Option<&EventMask>,
    ) -> Result<Histogram, GateError> {
        let fine = sample.scales.binner(parameter, FINE as u32)?;
        let grid = sample.scales.binner(parameter, FLOWJO_RESOLUTION)?;
        let mut counts = vec![0.0; FINE];
        let mut on_grid = vec![0; FLOWJO_RESOLUTION as usize];
        let mut events = 0;
        let mut top = (f64::NEG_INFINITY, 0);
        for_each_event(
            &mut *sample.source,
            parameter,
            parameter,
            parent,
            |_, value, _| {
                let (at, cell) = (fine.event_bin(value), grid.event_bin(value));
                if at == NO_BIN || cell == NO_BIN {
                    return;
                }
                counts[usize::from(at)] += 1.0;
                on_grid[usize::from(cell)] += 1;
                events += 1;
                if value > top.0 {
                    top = (value, 1);
                } else if value == top.0 {
                    top.1 += 1;
                }
            },
        )?;
        Ok(Histogram {
            fine,
            grid,
            counts,
            on_grid,
            events,
            top,
        })
    }

    fn gates(
        &self,
        parameter: ParameterId,
        count: usize,
    ) -> Result<(Vec<BeadPeak>, Vec<BeadCheck>), GateError> {
        if self.events < MIN_EVENTS * count as u64 {
            return Err(no_gates(format!(
                "{} events are too few for {count} peaks",
                self.events
            )));
        }
        // Events beyond the ends of the axis pile up there and hide what they are.
        let mut counts = self.counts.clone();
        let beyond = std::mem::take(&mut counts[0]) + std::mem::take(&mut counts[FINE - 1]);
        let share = |events: f64| events / self.events as f64;
        if share(beyond) >= SIGNIFICANT {
            return Err(no_gates(format!(
                "{:.0}% of the events are beyond the ends of the axis, where no peak can be told from another",
                100.0 * share(beyond)
            )));
        }
        let density = smooth(&counts, sigma_for(self.events as f64));
        let hills = hills_of(&density, &counts, SIGNIFICANT * self.events as f64);
        let chosen = self.choose(&hills, count)?;

        // Where one peak ends and the next begins, small ones included.
        let ends: Vec<usize> = hills
            .windows(2)
            .map(|w| lowest(&density, w[0].at, w[1].at))
            .collect();
        let mut checks = Vec::new();
        let mut peaks = Vec::with_capacity(count);
        for (number, &k) in chosen.iter().enumerate() {
            let at = hills[k].at;
            let below = k.checked_sub(1).map(|k| ends[k]);
            let above = ends.get(k).copied();
            // The distance to the inner end, used on the outer side as well.
            let reach = match number {
                0 => above.map(|end| end - at),
                n if n + 1 == count => below.map(|end| at - end),
                _ => None,
            };
            let (mut from, mut to) = (below.unwrap_or(1), above.unwrap_or(FINE - 1));
            if let Some(reach) = reach {
                if number == 0 {
                    from = from.max(at.saturating_sub(reach));
                } else {
                    to = to.min(at + reach);
                }
            }
            // Neighbours share an end; the step it is in goes to the brighter one.
            let last = self.grid.resolution() as i64 - 1;
            let cell = |at: usize| self.grid.vertex_bin(self.fine.bin_value(at));
            let low = cell(from)?.clamp(0, last);
            let high = (cell(to)? - 1).clamp(low, last);
            let (low, high) = (low as usize, high as usize);
            let gate = Gate::range(
                parameter,
                Interval::closed(self.grid.bin_value(low), self.grid.bin_value(high)),
            );
            peaks.push(BeadPeak {
                gate,
                at: self.fine.bin_value(at),
                events: self.on_grid[low..=high].iter().sum(),
            });
            if let Some(&next) = chosen.get(number + 1) {
                let between = density[at..=hills[next].at]
                    .iter()
                    .copied()
                    .fold(f64::INFINITY, f64::min);
                let dip = between / hills[k].height.min(hills[next].height);
                if dip > OVERLAP {
                    checks.push(BeadCheck::Overlap {
                        lower: number,
                        percent: percent(dip),
                    });
                }
            }
        }

        let sizes = || peaks.iter().map(|peak| peak.events);
        let most = sizes().max().unwrap_or(0);
        if let Some((smallest, events)) = sizes().enumerate().min_by_key(|(_, events)| *events) {
            let part = events as f64 / most.max(1) as f64;
            if part < UNEVEN {
                checks.push(BeadCheck::Uneven {
                    smallest,
                    percent: percent(part),
                });
            }
        }
        checks.extend(
            sizes()
                .enumerate()
                .filter(|(_, events)| *events < FEW)
                .map(|(peak, _)| BeadCheck::Few { peak }),
        );
        let others: f64 = hills
            .iter()
            .enumerate()
            .filter(|(k, _)| !chosen.contains(k))
            .map(|(_, hill)| hill.events)
            .sum();
        if others > 0.0 {
            checks.push(BeadCheck::Others {
                percent: percent(share(others)),
            });
        }
        let ceiling = self.top.1 as f64 / hills[chosen[count - 1]].events;
        if self.top.1 > 1 && ceiling >= CEILING {
            checks.push(BeadCheck::Ceiling {
                percent: percent(ceiling),
            });
        }
        Ok((peaks, checks))
    }

    /// The `count` hills that are the beads, by their place in `hills`.
    fn choose(&self, hills: &[Hill], count: usize) -> Result<Vec<usize>, GateError> {
        let found = || {
            let places: Vec<String> = hills
                .iter()
                .map(|hill| {
                    format!(
                        "{} ({:.0}%)",
                        rounded(self.fine.bin_value(hill.at)),
                        100.0 * hill.events / self.events as f64
                    )
                })
                .collect();
            places.join(", ")
        };
        if hills.len() < count {
            return Err(no_gates(format!(
                "there should be {count} peaks and there are {}: {}",
                hills.len(),
                found()
            )));
        }
        let mut order: Vec<usize> = (0..hills.len()).collect();
        order.sort_by(|a, b| hills[*b].events.total_cmp(&hills[*a].events));
        let (kept, others) = order.split_at(count);
        let (most, least) = (hills[kept[0]].events, hills[kept[count - 1]].events);
        if others
            .first()
            .is_some_and(|k| hills[*k].events >= LEFT_OUT * least)
        {
            return Err(no_gates(format!(
                "there should be {count} peaks and there are {}: {}",
                hills.len(),
                found()
            )));
        }
        if least < UNLIKE * most {
            return Err(no_gates(format!(
                "the {count} peaks should have about as many events each and do not: {}",
                found()
            )));
        }
        let mut kept = kept.to_vec();
        kept.sort_unstable();
        Ok(kept)
    }
}

/// Smoothing for this many events, in steps of the fine histogram. It stays
/// well under the width of a bead peak, some ten steps on a usual axis.
fn sigma_for(events: f64) -> f64 {
    (4.0 * (events.max(1.0) / 2e4).powf(-0.2)).clamp(3.0, 10.0)
}

/// The peaks with at least `least` events, from low to high.
fn hills_of(density: &[f64], counts: &[f64], least: f64) -> Vec<Hill> {
    // Every rise and fall, then the shallowest dips closed one by one.
    let mut tops: Vec<usize> = Vec::new();
    let mut rising = true;
    for i in 1..density.len() {
        if density[i] > density[i - 1] {
            rising = true;
        } else if density[i] < density[i - 1] {
            if rising && density[i - 1] > 0.0 {
                tops.push(i - 1);
            }
            rising = false;
        }
    }
    let events_of = |tops: &[usize]| -> Vec<f64> {
        let mut from = 0;
        (0..tops.len())
            .map(|k| {
                let to = tops
                    .get(k + 1)
                    .map_or(counts.len(), |next| lowest(density, tops[k], *next));
                let events = counts[from..to].iter().sum();
                from = to;
                events
            })
            .collect()
    };
    loop {
        let shallowest = tops
            .windows(2)
            .enumerate()
            .map(|(k, w)| {
                let dip = density[lowest(density, w[0], w[1])] / density[w[0]].min(density[w[1]]);
                (k, dip)
            })
            .max_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((k, dip)) = shallowest
            && dip > DIP
        {
            let lower = k + usize::from(density[tops[k + 1]] < density[tops[k]]);
            tops.remove(lower);
            continue;
        }
        // The smallest speck next, so that its events go to its neighbours.
        let events = events_of(&tops);
        let smallest = events
            .iter()
            .copied()
            .enumerate()
            .min_by(|a, b| a.1.total_cmp(&b.1));
        match smallest {
            Some((k, few)) if few < least => {
                tops.remove(k);
            }
            _ => {
                return tops
                    .iter()
                    .zip(events)
                    .map(|(&at, events)| Hill {
                        at,
                        height: density[at],
                        events,
                    })
                    .collect();
            }
        }
    }
}

/// Where the density is lowest between two steps: the middle, when it is
/// lowest over a stretch.
fn lowest(density: &[f64], from: usize, to: usize) -> usize {
    let least = density[from..=to].iter().copied().fold(f64::INFINITY, f64::min);
    let low: Vec<usize> = (from..=to).filter(|&i| density[i] <= least).collect();
    low.get(low.len() / 2).copied().unwrap_or(from)
}

fn percent(share: f64) -> u8 {
    (100.0 * share).round().clamp(0.0, 100.0) as u8
}

/// A value to three digits, for a message.
fn rounded(value: f64) -> String {
    let digits = value.abs().log10().floor();
    if !digits.is_finite() {
        return "0".into();
    }
    let unit = 10f64.powf(digits - 2.0);
    let decimals = (2.0 - digits).clamp(0.0, 6.0) as usize;
    format!("{:.decimals$}", (value / unit).round() * unit)
}

fn no_gates(why: String) -> GateError {
    GateError::AutoGate(why)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gate::Scales;
    use crate::scale::{BiexSettings, Scale};
    use crate::source::Columns;

    /// A small repeatable generator: no test here depends on a seed from outside.
    struct Random(u64);

    impl Random {
        fn uniform(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }

        fn normal(&mut self) -> f64 {
            let (u, v) = (self.uniform().max(1e-300), self.uniform());
            (-2.0 * u.ln()).sqrt() * (2.0 * std::f64::consts::PI * v).cos()
        }
    }

    const BRIGHT: [f64; 4] = [700.0, 7_000.0, 31_000.0, 81_000.0];

    /// Forward scatter, side scatter and fluorescence of beads: how many of
    /// each brightness, and how wide a peak is as a share of its brightness.
    fn tube(kinds: &[(usize, f64)], width: f64) -> [Vec<f64>; 3] {
        let mut random = Random(0x9e37_79b9_7f4a_7c15);
        let mut columns = [Vec::new(), Vec::new(), Vec::new()];
        for &(events, bright) in kinds {
            for _ in 0..events {
                columns[0].push(80_000.0 + 3_000.0 * random.normal());
                columns[1].push(60_000.0 + 4_000.0 * random.normal());
                columns[2].push(bright * (1.0 + width * random.normal()) + 60.0 * random.normal());
            }
        }
        columns
    }

    fn even(events: usize) -> Vec<(usize, f64)> {
        BRIGHT.iter().map(|bright| (events, *bright)).collect()
    }

    fn scales() -> Scales {
        let scatter = Scale::linear(0.0, 262_144.0).unwrap();
        let glow = Scale::biex(BiexSettings {
            max_range: 262_144.0,
            pos: 4.5,
            neg: 0.0,
            width_basis: -10.0,
        })
        .unwrap();
        Scales::new()
            .with(0, scatter.clone())
            .with(1, scatter)
            .with(2, glow)
    }

    fn found(columns: &[Vec<f64>; 3]) -> Result<BeadGates, GateError> {
        let mut source = Columns::new(columns.to_vec()).unwrap();
        let mut sample = AutoSample {
            scales: &scales(),
            source: &mut source,
            parent: None,
        };
        auto_bead_gates(Some(&AutoStep::cells(0, 1)), 2, 4, &mut sample)
    }

    fn why(columns: &[Vec<f64>; 3]) -> String {
        match found(columns) {
            Err(GateError::AutoGate(why)) => why,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn each_peak_of_a_bead_tube_gets_its_gate() {
        for events in [150, 5_000] {
            let mut columns = tube(&even(events), 0.12);
            // Debris: small, and dim.
            let mut random = Random(7);
            for _ in 0..events {
                columns[0].push(3_000.0 + 800.0 * random.normal());
                columns[1].push(2_500.0 + 700.0 * random.normal());
                columns[2].push(100.0 * random.normal());
            }
            let gates = found(&columns).unwrap();
            assert_eq!(gates.checks, [], "{events}");
            let beads = gates.beads.unwrap();
            assert!(beads.fit.inside_events > 4 * events as u64 * 9 / 10);
            assert!(beads.fit.inside_events <= 4 * events as u64);
            assert_eq!(gates.events, beads.fit.inside_events);
            let mut before = f64::NEG_INFINITY;
            for (peak, bright) in gates.peaks.iter().zip(BRIGHT) {
                assert!((peak.at / bright - 1.0).abs() < 0.15, "{} for {bright}", peak.at);
                assert!(peak.events > events as u64 * 9 / 10 && peak.events <= events as u64);
                let crate::Shape::Range { range, .. } = &peak.gate.shape else {
                    panic!("{:?}", peak.gate);
                };
                // No event is in two gates.
                assert!(range.min.unwrap() > before);
                before = range.max.unwrap();
            }
        }
    }

    #[test]
    fn events_in_a_gate_are_counted_as_the_gate_counts_them() {
        let columns = tube(&even(2_000), 0.2);
        let gates = found(&columns).unwrap();
        let beads = gates.beads.unwrap().gate.prepare(&scales()).unwrap();
        for peak in &gates.peaks {
            let prepared = peak.gate.prepare(&scales()).unwrap();
            let inside = (0..columns[0].len())
                .filter(|&i| {
                    beads.contains(columns[0][i], columns[1][i])
                        && prepared.contains(columns[2][i], columns[2][i])
                })
                .count();
            assert_eq!(inside as u64, peak.events);
        }
    }

    #[test]
    fn what_is_not_four_like_peaks_is_refused_with_what_there_is() {
        let three = &even(2_000)[..3];
        assert!(why(&tube(three, 0.12)).contains("there are 3"));
        // One kind of cell with a wide spread of brightness.
        assert!(why(&tube(&[(8_000, 9_000.0)], 0.3)).contains("there are 1"));
        let mut five = even(2_000);
        five.push((2_000, 180.0e3));
        assert!(why(&tube(&five, 0.05)).contains("there are 5"));
        let mut rare = even(4_000);
        rare[1].0 = 600;
        assert!(why(&tube(&rare, 0.12)).contains("about as many"));
        assert!(why(&tube(&even(20), 0.12)).contains("too few"));
        // The brightest kind is off the axis.
        let mut off = even(2_000);
        off[3].1 = 600_000.0;
        assert!(why(&tube(&off, 0.05)).contains("beyond the ends"));
    }

    #[test]
    fn what_fits_but_is_doubtful_says_why() {
        let mut uneven = even(4_000);
        uneven[2].0 = 1_500;
        assert!(matches!(
            found(&tube(&uneven, 0.12)).unwrap().checks[..],
            [BeadCheck::Uneven { smallest: 2, .. }]
        ));
        let mut more = even(4_000);
        more.push((900, 180.0e3));
        assert!(matches!(
            found(&tube(&more, 0.05)).unwrap().checks[..],
            [BeadCheck::Others { .. }]
        ));
        let wide = found(&tube(&even(4_000), 0.3)).unwrap();
        assert!(
            wide.checks
                .iter()
                .any(|check| matches!(check, BeadCheck::Overlap { lower: 2, .. })),
            "{:?}",
            wide.checks
        );
        let mut limit = tube(&even(4_000), 0.12);
        limit[2].iter_mut().for_each(|value| *value = value.min(85_000.0));
        assert!(matches!(
            found(&limit).unwrap().checks[..],
            [BeadCheck::Ceiling { .. }]
        ));
        assert!(
            found(&tube(&even(80), 0.12))
                .unwrap()
                .checks
                .contains(&BeadCheck::Few { peak: 0 })
        );
    }
}
