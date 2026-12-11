//! UMAP (McInnes, Healy and Melville 2018) as umap-learn runs it, with the
//! defaults of FlowJo's UMAP: Euclidean distance, 15 nearest neighbours,
//! minimum distance 0.5 and two components.

use crate::fuzzy::{Graph, find_ab, fuzzy_graph};
use crate::knn::{Points, exact_knn};
use crate::rng::SplitMix64;
use crate::spectral::spectral_init;

/// UMAP settings. The defaults are FlowJo's; the rest are umap-learn's,
/// which FlowJo does not show.
#[derive(Debug, Clone, PartialEq)]
pub struct UmapSettings {
    /// Nearest neighbours, the event itself counted, as umap-learn and
    /// FlowJo count them. Larger keeps more global structure. Default 15.
    pub neighbors: usize,
    /// How tightly events may pack in the map, above 0 and at most
    /// `spread`. Default 0.5.
    pub min_dist: f64,
    /// Scale of the map's clusters. Default 1.
    pub spread: f64,
    /// Parameters made. Default 2.
    pub components: usize,
    /// Passes over the graph. `None` is umap-learn's rule: 500 up to 10,000
    /// events, 200 above.
    pub epochs: Option<usize>,
    /// Starting step, falling linearly to 0. Default 1.
    pub learning_rate: f64,
    /// Random repulsions per attraction. Default 5.
    pub negative_sample_rate: usize,
    /// Weight of the repulsions. Default 1.
    pub repulsion_strength: f64,
    /// Seed of the starting layout, the neighbour tree and the repulsions.
    pub seed: u64,
    /// Threads for neighbours, graph and starting layout; 0 means one per
    /// core. The layout passes run on one thread, as umap-learn's do when
    /// given a seed, so a seed gives the same map at any thread count.
    pub threads: usize,
}

impl Default for UmapSettings {
    fn default() -> Self {
        Self {
            neighbors: 15,
            min_dist: 0.5,
            spread: 1.0,
            components: 2,
            epochs: None,
            learning_rate: 1.0,
            negative_sample_rate: 5,
            repulsion_strength: 1.0,
            seed: 1,
            threads: 0,
        }
    }
}

/// Where a run is, passed to the progress callback once per epoch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UmapProgress {
    /// Epochs done, from 1.
    pub epoch: usize,
    /// Epochs the run takes.
    pub epochs: usize,
}

/// A finished UMAP map.
#[derive(Debug, Clone, PartialEq)]
pub struct UmapEmbedding {
    /// Parameters per event.
    pub components: usize,
    /// `components` values per input event, in input order, row-major.
    pub coords: Vec<f32>,
    /// Epochs run.
    pub epochs: usize,
    /// Whether the run started from the spectral layout (otherwise random).
    pub spectral: bool,
    /// Curve parameters fitted from `min_dist` and `spread`.
    pub a: f64,
    /// See `a`.
    pub b: f64,
}

impl UmapEmbedding {
    /// Event `i`'s values.
    pub fn event(&self, i: usize) -> &[f32] {
        &self.coords[i * self.components..(i + 1) * self.components]
    }
}

/// Why a UMAP run did not finish.
#[derive(Debug, Clone, PartialEq)]
pub enum UmapError {
    /// `values.len()` is not a multiple of `dims`, or `dims` is 0.
    Shape {
        /// Values given.
        values: usize,
        /// Parameters per event.
        dims: usize,
    },
    /// UMAP needs more events than neighbours and components.
    TooFewEvents {
        /// Events given.
        events: usize,
        /// The least that works with these settings.
        needed: usize,
    },
    /// More events than one run can index (2^32 - 1).
    TooManyEvents(usize),
    /// A value is NaN or infinite.
    NonFinite {
        /// Event, from 0.
        event: usize,
        /// Parameter, from 0.
        parameter: usize,
    },
    /// A setting is out of range; the text says which.
    Setting(&'static str),
    /// The progress callback asked to stop.
    Cancelled,
}

impl std::fmt::Display for UmapError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Shape { values, dims } => {
                write!(f, "{values} values do not split into events of {dims} parameters")
            }
            Self::TooFewEvents { events, needed } => {
                write!(
                    f,
                    "UMAP needs at least {needed} events with these settings; {events} given"
                )
            }
            Self::TooManyEvents(n) => write!(f, "{n} events is more than one UMAP run can take"),
            Self::NonFinite { event, parameter } => {
                write!(
                    f,
                    "event {event} has a value that is not a number in parameter {parameter}"
                )
            }
            Self::Setting(what) => write!(f, "UMAP setting out of range: {what}"),
            Self::Cancelled => write!(f, "UMAP run cancelled"),
        }
    }
}

impl std::error::Error for UmapError {}

/// Most components a run makes.
pub const MAX_COMPONENTS: usize = 16;

fn check(values: &[f32], dims: usize, s: &UmapSettings) -> Result<usize, UmapError> {
    if dims == 0 || values.len() % dims != 0 {
        return Err(UmapError::Shape {
            values: values.len(),
            dims,
        });
    }
    let n = values.len() / dims;
    if n >= u32::MAX as usize {
        return Err(UmapError::TooManyEvents(n));
    }
    if s.neighbors < 2 {
        return Err(UmapError::Setting("neighbours must be at least 2"));
    }
    if !(1..=MAX_COMPONENTS).contains(&s.components) {
        return Err(UmapError::Setting("components must be 1 to 16"));
    }
    if !(s.spread.is_finite() && s.spread > 0.0) {
        return Err(UmapError::Setting("spread must be above 0"));
    }
    if !(s.min_dist.is_finite() && s.min_dist > 0.0 && s.min_dist <= s.spread) {
        return Err(UmapError::Setting(
            "minimum distance must be above 0 and at most spread",
        ));
    }
    if s.epochs == Some(0) {
        return Err(UmapError::Setting("epochs must be at least 1"));
    }
    if !(s.learning_rate.is_finite() && s.learning_rate > 0.0) {
        return Err(UmapError::Setting("learning rate must be above 0"));
    }
    if !(s.repulsion_strength.is_finite() && s.repulsion_strength >= 0.0) {
        return Err(UmapError::Setting("repulsion strength must be 0 or more"));
    }
    let needed = (s.components + 2).max(3);
    if n < needed {
        return Err(UmapError::TooFewEvents { events: n, needed });
    }
    if let Some(pos) = values.iter().position(|v| !v.is_finite()) {
        return Err(UmapError::NonFinite {
            event: pos / dims,
            parameter: pos % dims,
        });
    }
    Ok(n)
}

/// Maps events to `settings.components` dimensions with UMAP.
///
/// `values` holds the events row by row, `dims` parameters each, on the
/// scale they are analysed on (FlowJo runs UMAP on the transformed,
/// compensated values). `progress` is called after every epoch and stops
/// the run by returning `false`.
///
/// Memory beyond the input is about `neighbors * 60` bytes per event, so
/// 1,000,000 events at 15 neighbours take about 900 MB at the peak, while
/// the neighbour table and the graph exist together.
pub fn umap(
    values: &[f32],
    dims: usize,
    settings: &UmapSettings,
    mut progress: impl FnMut(&UmapProgress) -> bool,
) -> Result<UmapEmbedding, UmapError> {
    let n = check(values, dims, settings)?;
    let threads = match settings.threads {
        0 => std::thread::available_parallelism().map_or(1, |t| t.get()),
        t => t,
    };
    let dim = settings.components;
    let k = (settings.neighbors - 1).min(n - 1);
    let neighbors = exact_knn(Points { values, dims }, k, settings.seed ^ 0x5EED, threads);
    let graph = fuzzy_graph(&neighbors, threads);
    drop(neighbors);

    let mut rng = SplitMix64::new(settings.seed);
    let start = spectral_init(&graph, values, dims, dim, &mut rng, threads);
    let spectral = start.is_some();
    let mut y: Vec<f32> = match start {
        Some(s) => {
            let max = s.iter().fold(0.0f64, |a, v| a.max(v.abs()));
            let expand = if max > 0.0 { 10.0 / max } else { 1.0 };
            s.iter()
                .map(|v| (v * expand + rng.gaussian() * 1e-4) as f32)
                .collect()
        }
        None => (0..n * dim)
            .map(|_| (rng.next_f64() * 20.0 - 10.0) as f32)
            .collect(),
    };
    // umap-learn rescales each column to [0, 10] before laying out.
    for c in 0..dim {
        let (lo, hi) = y
            .iter()
            .skip(c)
            .step_by(dim)
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(l, h), &v| {
                (l.min(v), h.max(v))
            });
        let span = hi - lo;
        for v in y.iter_mut().skip(c).step_by(dim) {
            *v = if span > 0.0 { 10.0 * (*v - lo) / span } else { 0.0 };
        }
    }

    let epochs = settings.epochs.unwrap_or(if n <= 10_000 { 500 } else { 200 });
    let (a, b) = find_ab(settings.spread, settings.min_dist);
    layout(
        &graph,
        &mut y,
        dim,
        epochs,
        a as f32,
        b as f32,
        settings,
        &mut rng,
        &mut progress,
    )?;

    Ok(UmapEmbedding {
        components: dim,
        coords: y,
        epochs,
        spectral,
        a,
        b,
    })
}

fn clip(v: f32) -> f32 {
    v.clamp(-4.0, 4.0)
}

/// umap-learn's `optimize_layout_euclidean`, one thread, `move_other` on.
#[allow(clippy::too_many_arguments)]
fn layout(
    g: &Graph,
    y: &mut [f32],
    dim: usize,
    epochs: usize,
    a: f32,
    b: f32,
    s: &UmapSettings,
    rng: &mut SplitMix64,
    progress: &mut impl FnMut(&UmapProgress) -> bool,
) -> Result<(), UmapError> {
    let n = g.len();
    // Edges lighter than max / epochs are never sampled; umap-learn drops them.
    let max_w = g.weights.iter().fold(0.0f32, |m, &w| m.max(w));
    let floor = max_w / epochs as f32;
    let mut heads = Vec::new();
    let mut tails = Vec::new();
    let mut per_sample = Vec::new();
    for i in 0..n {
        let (ts, ws) = g.row(i);
        for (&t, &w) in ts.iter().zip(ws) {
            if w >= floor && w > 0.0 {
                heads.push(i as u32);
                tails.push(t);
                per_sample.push(f64::from(max_w) / f64::from(w));
            }
        }
    }
    let neg_rate = s.negative_sample_rate as f64;
    let per_negative: Vec<f64> = per_sample.iter().map(|e| e / neg_rate.max(1e-300)).collect();
    let mut next = per_sample.clone();
    let mut next_negative = per_negative.clone();
    let gamma = s.repulsion_strength as f32;
    let two_ab = 2.0 * a * b;
    let mut head = vec![0.0f32; dim];

    for epoch in 0..epochs {
        let alpha = (s.learning_rate * (1.0 - epoch as f64 / epochs as f64)) as f32;
        let now = epoch as f64;
        for e in 0..heads.len() {
            if next[e] > now {
                continue;
            }
            let (j, k) = (heads[e] as usize, tails[e] as usize);
            let mut d2 = 0.0f32;
            for c in 0..dim {
                let d = y[j * dim + c] - y[k * dim + c];
                d2 += d * d;
            }
            let coeff = if d2 > 0.0 {
                -two_ab * d2.powf(b - 1.0) / (a * d2.powf(b) + 1.0)
            } else {
                0.0
            };
            for c in 0..dim {
                let grad = clip(coeff * (y[j * dim + c] - y[k * dim + c]));
                y[j * dim + c] += grad * alpha;
                y[k * dim + c] -= grad * alpha;
            }
            next[e] += per_sample[e];

            if s.negative_sample_rate > 0 {
                let draws = ((now - next_negative[e]) / per_negative[e]).max(0.0) as usize;
                head.copy_from_slice(&y[j * dim..(j + 1) * dim]);
                for _ in 0..draws {
                    let o = rng.below(n as u64) as usize;
                    if o == j {
                        continue;
                    }
                    let mut d2 = 0.0f32;
                    for c in 0..dim {
                        let d = head[c] - y[o * dim + c];
                        d2 += d * d;
                    }
                    let coeff = if d2 > 0.0 {
                        2.0 * gamma * b / ((0.001 + d2) * (a * d2.powf(b) + 1.0))
                    } else {
                        0.0
                    };
                    if coeff > 0.0 {
                        for c in 0..dim {
                            head[c] += clip(coeff * (head[c] - y[o * dim + c])) * alpha;
                        }
                    }
                }
                y[j * dim..(j + 1) * dim].copy_from_slice(&head);
                next_negative[e] += draws as f64 * per_negative[e];
            }
        }
        if !progress(&UmapProgress {
            epoch: epoch + 1,
            epochs,
        }) {
            return Err(UmapError::Cancelled);
        }
    }
    Ok(())
}
