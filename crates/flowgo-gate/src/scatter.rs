//! Tells cells from debris on two scatter areas, for the "Cells" gate.
//!
//! Debris scatters several times less light than cells do, so on a linear
//! axis all of it falls in a few cells of the plot. There it is the densest
//! spot however few events it holds, and an outline of the densest cluster
//! settles on it. On logarithmic axes debris and cells are two clusters of
//! much the same width, and the one with the more events is the higher one.
//! So the clusters are told apart on a logarithmic grid, whatever the axes
//! of the plot are, and the outline is then drawn on the plot from the
//! events that are left.

use crate::auto::{N, blur, encloses, enough_events, highest, interior, outline_of, smooth, watershed};
use crate::error::GateError;

/// Decades the logarithmic grid covers, down from the upper end of the axis.
const DECADES: f64 = 4.0;
/// Grid steps per decade.
const PER_DECADE: f64 = N as f64 / DECADES;
/// How much more forward scatter the next cluster must have for a cluster to
/// be debris, in decades: 2.2 times. Doublets have twice that of single
/// cells, and the white cells of blood differ by less.
const GAP: f64 = 0.35;
/// How much more side scatter it must have as well: twice. Dead cells of some
/// kinds have as little forward scatter as this against live ones, at the
/// same side scatter, and are no debris.
const LIFT: f64 = 0.3;
/// The least share of the events the clusters above debris hold together.
const LEAST_CELLS: f64 = 0.12;
/// How far the cells of a sample lie from those of every other when they do
/// not fit the plate, in decades. Nearer ones pass for the same cells.
const ALONE: f64 = 0.2;
/// How far down its sides the cluster of the cells ends on the logarithmic
/// grid, as a share of its peak. No gate reaches past it: on a linear axis
/// the cells may be only a few steps from the debris, or from zero.
const END: f64 = 0.03;
/// A cluster smaller than this share of the largest one is not taken for the
/// cells because the rest of the plate has its cells there.
const RIVAL: f64 = 0.5;
/// With this share of its events above the debris, a sample is not mostly
/// debris, even where that is its highest peak.
const MOST: f64 = 0.5;
/// How near a cluster lies to the debris of another sample to pass for
/// debris too, in decades.
const SAME: f64 = 0.1;
/// The samples whose debris a cluster must lie as near to.
const WITNESSES: usize = 2;

/// The logarithmic grid of two scatter parameters.
pub(crate) struct LogGrid {
    /// The logarithm of the value at the low end of each axis.
    low: [f64; 2],
}

impl LogGrid {
    /// A grid that ends where the plot's own axes do, or `None` when an axis
    /// shows nothing above zero.
    pub(crate) fn new(ends: [f64; 2]) -> Option<LogGrid> {
        ends.iter()
            .all(|end| *end > 0.0 && end.is_finite())
            .then(|| LogGrid {
                low: ends.map(|end| end.log10() - DECADES),
            })
    }

    /// Where a value falls along an axis, in grid steps.
    fn along(&self, axis: usize, value: f64) -> f64 {
        if value > 0.0 {
            ((value.log10() - self.low[axis]) * PER_DECADE).clamp(0.0, N as f64 - 1.0)
        } else {
            0.0
        }
    }

    /// Where a point falls, in grid steps.
    pub(crate) fn place(&self, x: f64, y: f64) -> [f64; 2] {
        [self.along(0, x), self.along(1, y)]
    }

    /// The cell a point falls in.
    pub(crate) fn cell(&self, x: f64, y: f64) -> usize {
        let [x, y] = self.place(x, y);
        y as usize * N + x as usize
    }
}

/// A cluster on the logarithmic grid.
#[derive(Debug, Clone, Copy)]
struct Cluster {
    /// The label of its cells.
    label: u32,
    /// Where it peaks, in grid steps.
    at: [f64; 2],
    /// Its share of the events.
    share: f64,
}

/// The clusters of one sample, or of several together.
pub(crate) struct Survey {
    clusters: Vec<Cluster>,
    label: Vec<u32>,
    counts: Vec<f64>,
    sigma: f64,
}

/// Which clusters of a sample are which.
#[derive(Debug, Clone, Copy)]
struct Reading {
    /// Where the debris peaks, when the sample shows any.
    debris: Option<[f64; 2]>,
    /// The cluster taken for the cells.
    cells: Cluster,
}

/// The straight line on the logarithmic grid that debris lies below.
#[derive(Debug, Clone, Copy)]
struct Line {
    /// The direction from debris to cells, a unit vector.
    toward: [f64; 2],
    /// How far along it the line crosses.
    at: f64,
}

impl Line {
    fn along(&self, point: [f64; 2]) -> f64 {
        point[0] * self.toward[0] + point[1] * self.toward[1]
    }

    fn keeps(&self, point: [f64; 2]) -> bool {
        self.along(point) >= self.at
    }
}

/// The debris of a sample that shows it beside its cells.
#[derive(Debug, Clone, Copy)]
struct Seen {
    /// Where the debris peaks.
    debris: [f64; 2],
    /// Where the cells peak.
    cells: [f64; 2],
    /// The line between the two.
    line: Line,
}

/// What the samples of a plate have in common.
#[derive(Debug, Clone)]
pub(crate) struct Plate {
    /// Where each sample that shows debris beside its cells has it, and the
    /// line above it.
    debris: Vec<Seen>,
    /// Where the cells of the middle sample peak.
    cells: [f64; 2],
    /// Where the cells of every sample peak.
    all: Vec<[f64; 2]>,
}

/// The part of the logarithmic grid that a sample's cells are in.
pub(crate) struct Region {
    label: Vec<u32>,
    cells: Option<u32>,
    line: Option<Line>,
    /// Where the cells end.
    outline: Vec<(i64, i64)>,
    /// Clusters found, debris included.
    pub(crate) clusters: usize,
    /// Whether the sample's events are mostly where the other samples have debris.
    pub(crate) on_debris: bool,
    /// Whether no other sample has its cells near this one's.
    pub(crate) elsewhere: bool,
}

impl Region {
    /// Whether an event is counted: it is not debris.
    pub(crate) fn keeps(&self, grid: &LogGrid, x: f64, y: f64) -> bool {
        self.line.is_none_or(|line| line.keeps(grid.place(x, y)))
    }

    /// Whether a gate may take in this point.
    pub(crate) fn reaches(&self, grid: &LogGrid, x: f64, y: f64) -> bool {
        let [x, y] = grid.place(x, y);
        encloses(&self.outline, (x as i64, y as i64))
    }

    /// Whether an event that is not debris lies in the cluster of the cells.
    pub(crate) fn holds(&self, grid: &LogGrid, x: f64, y: f64) -> bool {
        self.cells
            .is_none_or(|cells| self.label[grid.cell(x, y)] == cells)
    }
}

fn apart(a: [f64; 2], b: [f64; 2]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt() / PER_DECADE
}

fn middle(mut values: Vec<f64>) -> Option<f64> {
    values.sort_unstable_by(f64::total_cmp);
    values.get(values.len() / 2).copied()
}

fn middle_point(points: impl Iterator<Item = [f64; 2]> + Clone) -> Option<[f64; 2]> {
    Some([
        middle(points.clone().map(|p| p[0]).collect())?,
        middle(points.map(|p| p[1]).collect())?,
    ])
}

impl Survey {
    /// Finds the clusters in the events counted on the logarithmic grid.
    pub(crate) fn of(counts: &[f64]) -> Result<Survey, GateError> {
        let inner = interior(counts);
        let total = enough_events(&inner)?;
        // A few hundredths of a decade, wider for fewer events.
        let sigma = (4.0 * (total / 1e4).powf(-1.0 / 6.0)).clamp(3.0, 7.5);
        let basins = watershed(&blur(&inner, sigma), &inner);
        let clusters = basins
            .significant()
            .into_iter()
            .map(|b| {
                let basin = &basins.basins[b];
                Cluster {
                    label: b as u32,
                    at: [(basin.peak_cell % N) as f64, (basin.peak_cell / N) as f64],
                    share: basin.mass / total,
                }
            })
            .collect();
        Ok(Survey {
            clusters,
            label: basins.label,
            counts: inner,
            sigma,
        })
    }

    /// Tells the sample's cells from its debris. With `around`, of clusters
    /// that could each be the cells, the one nearest to it.
    fn read(&self, around: Option<[f64; 2]>) -> Option<Reading> {
        // The clusters come lowest forward scatter first. Debris is every
        // cluster below the widest gap that leaves enough events above it.
        let mut from = 0;
        for at in 1..self.clusters.len() {
            let above: f64 = self.clusters[at..].iter().map(|c| c.share).sum();
            let gap = (self.clusters[at].at[0] - self.clusters[at - 1].at[0]) / PER_DECADE;
            let lift = (self.clusters[at].at[1] - self.clusters[at - 1].at[1]) / PER_DECADE;
            if gap >= GAP && lift >= LIFT && above >= LEAST_CELLS {
                from = at;
            }
        }
        let (below, above) = self.clusters.split_at(from);
        let largest = |clusters: &[Cluster]| {
            clusters
                .iter()
                .copied()
                .max_by(|a, b| a.share.total_cmp(&b.share))
        };
        let most = largest(above)?;
        let cells = around
            .and_then(|around| {
                above
                    .iter()
                    .copied()
                    .filter(|c| c.share >= RIVAL * most.share)
                    .min_by(|a, b| apart(a.at, around).total_cmp(&apart(b.at, around)))
            })
            .unwrap_or(most);
        Some(Reading {
            debris: largest(below).map(|c| c.at),
            cells,
        })
    }

    /// The line across the emptiest place between debris and cells.
    fn line_between(&self, debris: [f64; 2], cells: [f64; 2]) -> Option<Line> {
        let length = apart(debris, cells) * PER_DECADE;
        if length < 2.0 {
            return None;
        }
        let toward = [(cells[0] - debris[0]) / length, (cells[1] - debris[1]) / length];
        let along = |p: [f64; 2]| p[0] * toward[0] + p[1] * toward[1];
        // Every projection is counted from a start that none falls before.
        let start = N as f64 * (toward[0].min(0.0) + toward[1].min(0.0));
        let mut profile = vec![0.0; 2 * N + 1];
        for (cell, &count) in self.counts.iter().enumerate() {
            if count > 0.0 {
                let at = along([(cell % N) as f64, (cell / N) as f64]) - start;
                profile[at as usize] += count;
            }
        }
        let profile = smooth(&profile, self.sigma);
        let (first, last) = ((along(debris) - start) as usize, (along(cells) - start) as usize);
        let lowest = (first..=last).min_by(|&a, &b| profile[a].total_cmp(&profile[b]))?;
        Some(Line {
            toward,
            at: lowest as f64 + 0.5 + start,
        })
    }

    /// [`Survey::line_between`] where the events thin out between the two:
    /// `None` when they only grow denser from the debris to the cells.
    fn valley_between(&self, debris: [f64; 2], cells: [f64; 2]) -> Option<Line> {
        self.line_between(debris, cells)
            .filter(|line| line.at > line.along(debris) + 2.0)
    }

    /// Where the cells end on the grid, debris left out.
    fn outline(&self, region: &Region) -> Vec<(i64, i64)> {
        let point = |cell: usize| [(cell % N) as f64, (cell / N) as f64];
        let mut counts = self.counts.clone();
        if let Some(line) = region.line {
            for (cell, count) in counts.iter_mut().enumerate() {
                if !line.keeps(point(cell)) {
                    *count = 0.0;
                }
            }
        }
        let density = blur(&counts, self.sigma);
        let basins = watershed(&density, &counts);
        // From the top of the cells' own cluster, over any others beside it.
        let own = vec![true; basins.basins.len()];
        let mode = (0..N * N)
            .filter(|&cell| region.cells.is_none_or(|cells| self.label[cell] == cells))
            .max_by(|&a, &b| density[a].total_cmp(&density[b]))
            .unwrap_or_else(|| highest(&density));
        outline_of(&density, &basins, &own, mode, END, None, |_| true).outline
    }

    /// The share of the events that lie above a line.
    fn share_above(&self, line: Line) -> f64 {
        let (mut above, mut all) = (0.0, 0.0);
        for (cell, &count) in self.counts.iter().enumerate() {
            if count > 0.0 {
                all += count;
                if line.keeps([(cell % N) as f64, (cell / N) as f64]) {
                    above += count;
                }
            }
        }
        above / all
    }

    /// The part of the grid this sample's cells are in, judged with the
    /// other samples of its plate when there are any.
    pub(crate) fn region(&self, plate: Option<&Plate>) -> Option<Region> {
        let reading = self.read(plate.map(|p| p.cells))?;
        let mut region = Region {
            label: self.label.clone(),
            cells: Some(reading.cells.label),
            line: reading
                .debris
                .and_then(|debris| self.line_between(debris, reading.cells.at)),
            outline: Vec::new(),
            clusters: self.clusters.len(),
            on_debris: false,
            elsewhere: plate.is_some_and(|p| p.is_alone(reading.cells.at)),
        };
        if region.line.is_none()
            && let Some(line) = plate.and_then(|p| p.debris_line(reading.cells.at))
        {
            // One cluster, where other samples have their debris: whatever
            // cells there are lie above the line of those.
            let above = self.share_above(line);
            region.on_debris = above < MOST;
            if above >= LEAST_CELLS {
                region.line = Some(line);
                region.cells = None;
            }
        }
        if region.line.is_none()
            && let Some((debris, line)) = plate.and_then(|p| p.debris_below(reading.cells.at))
        {
            // The same cells have debris in other samples. Here the two have
            // grown together into one cluster, so the line goes where the
            // events thin out between them, or else where the others have it.
            region.line = self.valley_between(debris, reading.cells.at).or(Some(line));
        }
        region.outline = self.outline(&region);
        Some(region)
    }
}

/// What one sample tells about its plate.
pub(crate) struct Summary {
    debris: Option<Seen>,
    cells: [f64; 2],
}

impl Summary {
    pub(crate) fn of(survey: &Survey) -> Option<Summary> {
        let reading = survey.read(None)?;
        Some(Summary {
            debris: reading.debris.and_then(|debris| {
                Some(Seen {
                    debris,
                    cells: reading.cells.at,
                    line: survey.line_between(debris, reading.cells.at)?,
                })
            }),
            cells: reading.cells.at,
        })
    }
}

impl Plate {
    pub(crate) fn of(samples: &[Summary]) -> Option<Plate> {
        Some(Plate {
            debris: samples.iter().filter_map(|s| s.debris).collect(),
            cells: middle_point(samples.iter().map(|s| s.cells))?,
            all: samples.iter().map(|s| s.cells).collect(),
        })
    }

    /// Whether the cells of one sample, itself among the plate's, lie far
    /// from those of every other, on a plate where that is unusual.
    fn is_alone(&self, at: [f64; 2]) -> bool {
        let alone = |at: [f64; 2]| {
            self.all
                .iter()
                .filter(|other| apart(**other, at) <= ALONE)
                .count()
                <= 1
        };
        alone(at) && 2 * self.all.iter().filter(|other| alone(**other)).count() < self.all.len()
    }

    /// Where the samples whose cells lie near these show their debris, and
    /// the line above it in the nearest of them.
    fn debris_below(&self, cells: [f64; 2]) -> Option<([f64; 2], Line)> {
        let mut near: Vec<&Seen> = self
            .debris
            .iter()
            .filter(|seen| apart(seen.cells, cells) <= ALONE)
            .collect();
        near.sort_by(|a, b| apart(a.cells, cells).total_cmp(&apart(b.cells, cells)));
        let line = near.get(WITNESSES - 1).and(near.first())?.line;
        Some((middle_point(near.iter().map(|seen| seen.debris))?, line))
    }

    /// The line above the debris of the nearest sample, for a cluster that
    /// lies where several samples have their debris.
    fn debris_line(&self, at: [f64; 2]) -> Option<Line> {
        let mut near: Vec<(f64, Line)> = self
            .debris
            .iter()
            .map(|seen| (apart(seen.debris, at), seen.line))
            .filter(|(distance, _)| *distance <= SAME)
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        (near.len() >= WITNESSES).then(|| near.first().map(|(_, line)| *line))?
    }
}
