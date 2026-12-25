//! Tells live from dead cells on a viability dye, for the "Live" gate.
//!
//! The dye is measured against a scatter area. Live cells take up a little of
//! it, and glow a little of their own, both in proportion to their size, and
//! dead cells take up many times more, also in proportion. So what parts the
//! two is the dye per unit of scatter, not the dye itself, whose values run
//! together where a large live cell is as bright as a small dead one. On a
//! plot the line that parts them runs through zero.
//!
//! The axis of the plot is not used to find the clusters. A biexponential
//! axis that is narrow around zero shows live cells that unmixing has put
//! around zero as two clusters, one on each side of it, with a gap in the
//! middle that is not in the cells. Here the axis is an inverse hyperbolic
//! sine whose linear part is as wide as the densest cluster of a usual sample.

use crate::auto::{Check, FewSamples, Placement, smooth};

/// The axis: steps per unit, and where it starts and ends.
const PER_UNIT: f64 = 20.0;
const LOW: f64 = -9.0;
const HIGH: f64 = 12.0;
const BINS: usize = ((HIGH - LOW) * PER_UNIT) as usize;

/// The share of the events whose narrowest stretch gives a cluster's width.
const CORE: f64 = 0.1;
/// Standard deviations of a normal curve in the stretch that holds that share.
const CORE_WIDTH: f64 = 0.2513;
/// The fewest events in that stretch.
const CORE_EVENTS: usize = 20;
/// A gap parts two clusters when it is this much lower than the lower of
/// their peaks, as a share of that peak.
const GAP: f64 = 0.25;
/// The same for a gap where the other samples have theirs.
const EXPECTED_GAP: f64 = 0.08;
/// How near to the gap of the other samples such a gap must lie.
const EXPECTED_WITHIN: f64 = 0.7;
/// A cluster holds at least this share of the events, and this many.
const LEAST_SHARE: f64 = 0.03;
const LEAST_EVENTS: f64 = 20.0;
/// A cluster below this holds no more dye than cells without any.
const NO_DYE: f64 = 1.0;
/// Cells below this are brighter in another stain than the instrument can
/// measure, and unmixing has made their dye negative.
const OVERDRAWN: f64 = -3.0;
/// The samples whose gaps settle where the gap of all of them is: this many,
/// and one in so many.
const FEW_GAPS: usize = 3;
const GAPS_ONE_IN: usize = 10;
/// The least place on its axis of a gap that one kind of cells has for
/// itself. A gap nearer to zero lies among cells without dye.
const KIND_LEAST: f64 = 0.5;
/// A gap of one kind that would keep this share more of its cells than the
/// plate's gap does turns a whole group of cells from dead to live.
const TURNS: f64 = 0.2;
/// A few samples place the line for all only when the groups on both sides of
/// their gap hold these shares of their cells: a few brighter cells in a
/// dyed group make a gap too, and so do a few dim ones in a live group.
const DYED_LEAST: f64 = 0.2;
const LIVE_LEAST: f64 = 0.1;
/// The height of a lone cluster, as a share of its peak, at which its flanks
/// are measured, and how much wider the upper one must be for the cells
/// outside its core to lie above it.
const FLANK: f64 = 0.2;
const LEANS: f64 = 0.07;
/// Standard deviations between the peak of a lone live cluster and the line.
const BESIDE_LIVE: f64 = 3.0;
/// Standard deviations between the line and the peak of a lone dead cluster.
const BESIDE_DEAD: f64 = 2.0;
/// The gap of the other samples cuts through a lone cluster when the density
/// there is more than this share of its peak.
const SLOPE: f64 = 0.7;
/// Half the width of the line's edge, and the share of the events on it that
/// makes a gate worth a look.
const EDGE: f64 = 0.2;
const EDGE_SHARE: f64 = 0.1;
/// How far from the line of the other samples a line is unlike theirs.
const UNLIKE: f64 = 1.2;

/// The dye per unit of scatter of one sample's events.
pub(crate) struct Ratios(Vec<f64>);

/// A histogram of ratios on the axis of a plate.
pub(crate) struct Histogram {
    counts: Vec<f64>,
    events: f64,
}

/// What the samples of a plate have in common.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Common {
    /// The ratio at which the axis turns from linear to logarithmic.
    unit: f64,
    /// Where the gap between live and dead cells usually lies, as a ratio.
    gap: Option<f64>,
    /// Whether the samples are all of one kind of cells.
    of_kind: bool,
    /// The samples that gap is of, when they are too few to speak for the
    /// plate and only stand in for want of any other.
    few: Option<FewSamples>,
    /// Which side of such a gap a group at it belongs to, when the samples of
    /// the same kind of cells together tell: true for live.
    live_side: Option<bool>,
}

/// Where live cells end in one sample.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LiveCut {
    /// The most dye per unit of scatter a live cell has.
    pub(crate) ratio: f64,
    pub(crate) clusters: usize,
    pub(crate) placement: Placement,
    pub(crate) check: Option<Check>,
}

impl Ratios {
    pub(crate) fn new(mut values: Vec<f64>) -> Ratios {
        values.retain(|v| v.is_finite());
        values.sort_unstable_by(f64::total_cmp);
        Ratios(values)
    }

    /// The standard deviation of the densest cluster, from its core.
    pub(crate) fn width(&self) -> Option<f64> {
        let values = &self.0;
        let core = ((values.len() as f64 * CORE) as usize).max(CORE_EVENTS);
        let narrowest = values
            .windows(core + 1)
            .map(|stretch| stretch[core] - stretch[0])
            .min_by(f64::total_cmp)?;
        let share = core as f64 / values.len() as f64;
        (narrowest > 0.0).then(|| narrowest / CORE_WIDTH * CORE / share)
    }

    pub(crate) fn histogram(&self, unit: f64) -> Histogram {
        let mut counts = vec![0.0; BINS];
        for value in &self.0 {
            counts[bin_of((value / unit).asinh())] += 1.0;
        }
        Histogram {
            counts,
            events: self.0.len() as f64,
        }
    }
}

/// The ratio at which the axis of a plate turns logarithmic: the width of
/// the densest cluster of its middle sample.
pub(crate) fn middle_width(mut widths: Vec<f64>) -> f64 {
    widths.sort_unstable_by(f64::total_cmp);
    widths.get(widths.len() / 2).copied().unwrap_or(1.0)
}

fn bin_of(place: f64) -> usize {
    (((place - LOW) * PER_UNIT).max(0.0) as usize).min(BINS - 1)
}

fn place_of(bin: usize) -> f64 {
    LOW + (bin as f64 + 0.5) / PER_UNIT
}

/// The clusters of a histogram, low to high, and the gaps between them.
struct Clusters {
    density: Vec<f64>,
    peaks: Vec<usize>,
    gaps: Vec<usize>,
}

impl Clusters {
    /// The bin with the lowest density in a stretch.
    fn lowest(&self, from: usize, to: usize) -> usize {
        (from..=to)
            .min_by(|&a, &b| self.density[a].total_cmp(&self.density[b]))
            .unwrap_or(from)
    }

    /// How deep a gap is: its density as a share of the lower peak beside it.
    fn depth(&self, gap: usize) -> f64 {
        self.density[self.gaps[gap]] / self.density[self.peaks[gap]].min(self.density[self.peaks[gap + 1]])
    }

    fn deepest(&self) -> Option<usize> {
        (0..self.gaps.len()).min_by(|&a, &b| self.depth(a).total_cmp(&self.depth(b)))
    }

    /// The gap nearest to a place on the axis.
    fn nearest(&self, place: f64) -> Option<usize> {
        let away = |gap: usize| (place_of(self.gaps[gap]) - place).abs();
        (0..self.gaps.len()).min_by(|&a, &b| away(a).total_cmp(&away(b)))
    }

    /// Joins the clusters on either side of a gap, under the higher peak.
    fn join(&mut self, gap: usize) {
        let lower = usize::from(self.density[self.peaks[gap]] > self.density[self.peaks[gap + 1]]);
        self.peaks.remove(gap + lower);
        self.gaps.remove(gap);
    }

    /// The middle of the bottom of a gap.
    fn bottom(&self, gap: usize) -> f64 {
        let (from, to) = (self.peaks[gap], self.peaks[gap + 1]);
        let level = self.density[self.gaps[gap]] + 0.02 * self.density[from].min(self.density[to]);
        let mut flat = (from.max(bin_of(0.0))..=to).filter(|&bin| self.density[bin] <= level);
        let first = flat.next().unwrap_or(self.gaps[gap]);
        let last = flat.next_back().unwrap_or(first);
        (place_of(first) + place_of(last)) / 2.0
    }

    /// The standard deviation of the cluster around a peak, as a ratio, from
    /// its steeper side: the other one may hold a second cluster.
    fn deviation(&self, peak: usize, unit: f64) -> f64 {
        let half = self.density[peak] / 2.0;
        let below = (0..peak).rev().find(|&bin| self.density[bin] <= half);
        let above = (peak..BINS).find(|&bin| self.density[bin] <= half);
        let ratio = |bin: usize| unit * place_of(bin).sinh();
        let middle = ratio(peak);
        let (below, above) = (ratio(below.unwrap_or(0)), ratio(above.unwrap_or(BINS - 1)));
        (middle - below).min(above - middle) / 1.1774
    }

    /// Whether the cluster around a peak trails off further above it than
    /// below. A group of live cells does, with its few dyed ones above; one of
    /// dyed cells has its few live ones below.
    fn leans_up(&self, peak: usize) -> bool {
        let level = FLANK * self.density[peak];
        let below = (0..peak).rev().find(|&bin| self.density[bin] <= level);
        let above = (peak..BINS).find(|&bin| self.density[bin] <= level);
        let below = (peak - below.unwrap_or(0)) as f64;
        let above = (above.unwrap_or(BINS - 1) - peak) as f64;
        above - below >= LEANS * (above + below)
    }
}

impl Histogram {
    /// All the samples' histograms as one, each counting the same.
    fn pooled(samples: &[Histogram]) -> Histogram {
        let mut counts = vec![0.0; BINS];
        for sample in samples.iter().filter(|sample| sample.events > 0.0) {
            for (sum, count) in counts.iter_mut().zip(&sample.counts) {
                *sum += count / sample.events;
            }
        }
        let events: f64 = samples.iter().map(|sample| sample.events).sum();
        let sum: f64 = counts.iter().sum();
        counts
            .iter_mut()
            .for_each(|count| *count *= events / sum.max(1.0));
        Histogram { counts, events }
    }

    fn clusters(&self, wider: f64, gap: f64) -> Clusters {
        // More smoothing for fewer events.
        let sigma = (0.15 * (self.events.max(1.0) / 5_000.0).powf(-0.2)).clamp(0.12, 0.4);
        let density = smooth(&self.counts, sigma * wider * PER_UNIT);
        let floor = 0.01 * density.iter().copied().fold(0.0, f64::max);
        let peaks: Vec<usize> = (1..BINS - 1)
            .filter(|&i| density[i] > density[i - 1] && density[i] >= density[i + 1] && density[i] > floor)
            .collect();
        let mut found = Clusters {
            density,
            peaks,
            gaps: Vec::new(),
        };
        found.gaps = found
            .peaks
            .windows(2)
            .map(|pair| found.lowest(pair[0], pair[1]))
            .collect();
        let least = (LEAST_SHARE * self.events).max(LEAST_EVENTS);
        while !found.gaps.is_empty() {
            let shallowest = (0..found.gaps.len())
                .max_by(|&a, &b| found.depth(a).total_cmp(&found.depth(b)))
                .unwrap_or(0);
            if found.depth(shallowest) > 1.0 - gap {
                found.join(shallowest);
                continue;
            }
            let ends: Vec<usize> = std::iter::once(0)
                .chain(found.gaps.iter().copied())
                .chain(std::iter::once(BINS))
                .collect();
            let small = ends
                .windows(2)
                .position(|end| self.counts[end[0]..end[1]].iter().sum::<f64>() < least);
            let Some(small) = small else { break };
            // A small cluster belongs with the neighbour across its shallower gap.
            let gap = match small {
                0 => 0,
                last if last == found.gaps.len() => last - 1,
                at if found.density[found.gaps[at - 1]] >= found.density[found.gaps[at]] => at - 1,
                at => at,
            };
            found.peaks.remove(small);
            found.gaps.remove(gap);
        }
        // Neither cluster of the lowest two may be one without dye.
        while !found.gaps.is_empty()
            && (place_of(found.peaks[1]) <= NO_DYE || place_of(found.peaks[0]) < OVERDRAWN)
        {
            found.join(0);
        }
        // A cell without dye is alive, however far below zero the others are.
        let zero = bin_of(0.0);
        for gap in 0..found.gaps.len() {
            if found.gaps[gap] < zero {
                found.gaps[gap] = found.lowest(zero, found.peaks[gap + 1]);
            }
        }
        found
    }
}

impl Common {
    /// The ratio at which the axis turns logarithmic.
    pub(crate) fn unit(&self) -> f64 {
        self.unit
    }

    /// Where the gap between live and dead cells usually lies, as a ratio.
    pub(crate) fn gap(&self) -> Option<f64> {
        self.gap
    }

    /// The samples the gap is of, when they are too few to speak for the
    /// plate and there was no other.
    pub(crate) fn few(&self) -> Option<FewSamples> {
        self.few
    }

    /// The gaps of the samples that show one, low to high.
    fn gaps(unit: f64, samples: &[Histogram]) -> Vec<f64> {
        let mut gaps: Vec<f64> = samples
            .iter()
            .filter_map(|sample| {
                let found = sample.clusters(1.0, GAP);
                found.deepest().map(|gap| unit * found.bottom(gap).sinh())
            })
            .collect();
        gaps.sort_unstable_by(f64::total_cmp);
        gaps
    }

    /// The gap in one histogram, when dyed cells in plenty lie above it.
    fn between(unit: f64, cells: &Histogram) -> Option<f64> {
        let found = cells.clusters(1.0, GAP);
        let gap = found.bottom(found.deepest()?);
        let above = cells.counts[bin_of(gap)..].iter().sum::<f64>() / cells.events.max(1.0);
        (DYED_LEAST..=1.0 - LIVE_LEAST)
            .contains(&above)
            .then(|| unit * gap.sinh())
    }

    /// The gap that samples of one kind of cells show together, when they
    /// hold live and dyed cells in plenty. One that comes and goes between
    /// the samples is plain in all of them.
    pub(crate) fn between_all(unit: f64, samples: &[Histogram]) -> Option<f64> {
        if samples.len() < FEW_GAPS {
            return None;
        }
        Common::between(unit, &Histogram::pooled(samples))
    }

    /// The gaps of the samples that hold live and dyed cells in plenty, when
    /// there are at least [`FEW_GAPS`].
    pub(crate) fn between_each(unit: f64, samples: &[Histogram]) -> Vec<f64> {
        let gaps: Vec<f64> = samples
            .iter()
            .filter_map(|sample| Common::between(unit, sample))
            .collect();
        if gaps.len() < FEW_GAPS { Vec::new() } else { gaps }
    }

    /// The same with the gap of a few of the samples, or with that of others,
    /// for when these show none.
    pub(crate) fn with_gap(self, gap: Option<f64>, few: Option<FewSamples>) -> Common {
        Common { gap, few, ..self }
    }

    /// What samples with enough events of their own have in common.
    pub(crate) fn of(unit: f64, samples: &[Histogram]) -> Common {
        let gaps = Common::gaps(unit, samples);
        let enough = FEW_GAPS
            .min(samples.len())
            .max(samples.len().div_ceil(GAPS_ONE_IN));
        let gap = if !gaps.is_empty() && gaps.len() >= enough {
            Some(gaps[gaps.len() / 2])
        } else {
            // A gap too shallow to trust in one sample shows in all of them.
            let found = Histogram::pooled(samples).clusters(1.0, EXPECTED_GAP);
            found.deepest().map(|gap| unit * found.bottom(gap).sinh())
        };
        Common {
            unit,
            gap,
            of_kind: false,
            few: None,
            live_side: None,
        }
    }

    /// What the samples of one kind of cells have in common, when they show
    /// a gap of their own. `plate` is what all the samples have in common.
    ///
    /// Nothing when too few of them show a gap, when hardly any of their
    /// cells lie below it, or when it would turn a group of cells live that the plate's leaves out: with nearly all the
    /// cells of a kind in one dyed group, a few brighter ones make a gap that
    /// says nothing of whether the group is alive.
    pub(crate) fn of_kind(unit: f64, samples: &[Histogram], plate: &Common) -> Option<Common> {
        let gaps = Common::gaps(unit, samples);
        if gaps.len() < FEW_GAPS.max(samples.len().div_ceil(GAPS_ONE_IN)) {
            return None;
        }
        let gap = gaps[gaps.len() / 2];
        let place = |ratio: f64| (ratio / unit).asinh();
        if place(gap) < KIND_LEAST {
            return None;
        }
        let pooled = Histogram::pooled(samples);
        let share = |from: usize, to: usize| {
            pooled.counts[from..to.max(from)].iter().sum::<f64>() / pooled.events.max(1.0)
        };
        let line = bin_of(place(gap));
        let turned = plate.gap.map_or(0.0, |usual| share(bin_of(place(usual)), line));
        if turned > TURNS || share(0, line) < LEAST_SHARE {
            return None;
        }
        Some(Common {
            unit,
            gap: Some(gap),
            of_kind: true,
            few: None,
            live_side: None,
        })
    }

    /// The same for the samples of one kind of cells that show no gap. The
    /// gap of a few samples of other cells is no exact guide to them, and a
    /// group close to it may be on either side. All of them are taken for the
    /// same, by what their events show together.
    pub(crate) fn beside_gap_of_few(self, samples: &[Histogram]) -> Common {
        let found = Histogram::pooled(samples).clusters(1.0, GAP);
        let live_side = match (self.gap, &found.peaks[..]) {
            (Some(gap), &[peak]) => Some(self.is_live_side(&found, peak, gap)),
            _ => None,
        };
        Common { live_side, ..self }
    }

    /// Whether a lone group close to the gap of a few samples of other cells
    /// looks alive.
    fn is_live_side(&self, found: &Clusters, peak: usize, gap: f64) -> bool {
        self.unit * place_of(peak).sinh() <= gap && found.leans_up(peak)
    }

    /// The line for all the samples together, from their pooled events.
    pub(crate) fn cut(&self, samples: &[Histogram]) -> Option<LiveCut> {
        let pooled = Histogram::pooled(samples);
        let mut cut = self.cut_of(&pooled)?;
        if let Some(gap) = self.gap {
            cut.ratio = gap;
            cut.placement = Placement::Valley;
            cut.check = self.check(&pooled, gap, None);
        }
        Some(cut)
    }

    /// The line for one sample.
    pub(crate) fn cut_of(&self, sample: &Histogram) -> Option<LiveCut> {
        let unit = self.unit;
        let usual = self.gap.map(|gap| (gap / unit).asinh());
        let mut found = sample.clusters(1.0, GAP);
        if let (true, Some(usual)) = (found.gaps.is_empty(), usual) {
            let closer = sample.clusters(1.3, EXPECTED_GAP);
            let near = closer
                .nearest(usual)
                .is_some_and(|gap| (place_of(closer.gaps[gap]) - usual).abs() < EXPECTED_WITHIN);
            if near {
                found = closer;
            }
        }
        let clusters = found.peaks.len();
        let gap = usual.map_or_else(|| found.deepest(), |usual| found.nearest(usual));
        if let Some(gap) = gap {
            let ratio = unit * found.bottom(gap).sinh();
            return Some(LiveCut {
                ratio,
                clusters,
                placement: Placement::Valley,
                check: self.check(sample, ratio, None),
            });
        }

        // One cluster. Without a gap in the other samples it is the live one.
        let &peak = found.peaks.first()?;
        let middle = unit * place_of(peak).sinh();
        let deviation = found.deviation(peak, unit);
        let beside = middle + BESIDE_LIVE * deviation;
        let Some(gap) = self.gap else {
            // Cells without the dye lie around zero once their own glow is
            // unmixed. Any others may hold it or not.
            let unsure = (place_of(peak) > NO_DYE).then_some(Check::OneGroup);
            return Some(LiveCut {
                ratio: beside,
                clusters,
                placement: Placement::Spread,
                check: self.check(sample, beside, unsure),
            });
        };
        let near = (middle - gap).abs() < BESIDE_DEAD * deviation;
        // Close to the gap of a few samples of other cells, the shape of the
        // group tells which side it is on.
        let live_side = (near && self.few.is_some()).then(|| {
            self.live_side
                .unwrap_or_else(|| self.is_live_side(&found, peak, gap))
        });
        let ratio = if near && (self.of_kind || live_side == Some(false)) {
            // The same cells as the others: their live and dead ones run
            // together here, and end where they do there.
            gap
        } else if middle <= gap || live_side == Some(true) {
            // Live cells, up to where the other samples part them from dead
            // ones, unless these reach further.
            let further = (beside / unit).asinh() >= (gap / unit).asinh() + 1.0;
            if further { beside } else { beside.max(gap) }
        } else if found.density[bin_of((gap / unit).asinh())] <= SLOPE * found.density[peak] {
            gap
        } else {
            gap.min(middle - BESIDE_DEAD * deviation).max(0.0)
        };
        Some(LiveCut {
            ratio,
            clusters,
            placement: Placement::Shared,
            check: self.check(sample, ratio, near.then_some(Check::Between)),
        })
    }

    /// Why a line is worth a look, when it is.
    fn check(&self, sample: &Histogram, ratio: f64, known: Option<Check>) -> Option<Check> {
        let place = (ratio / self.unit).asinh();
        let sum =
            |from: usize, to: usize| sample.counts[from..to].iter().sum::<f64>() / sample.events.max(1.0);
        let edge = sum(bin_of(place - EDGE), bin_of(place + EDGE) + 1);
        let unlike = || {
            let usual = (self.gap? / self.unit).asinh();
            ((place - usual).abs() > UNLIKE).then_some(Check::Unlike)
        };
        known
            .or_else(unlike)
            .or_else(|| {
                (edge > EDGE_SHARE).then(|| Check::Edge {
                    percent: (100.0 * edge).round() as u8,
                })
            })
            .or_else(|| (sum(0, bin_of(place) + 1) < 0.5).then_some(Check::MostlyDyed))
    }
}
