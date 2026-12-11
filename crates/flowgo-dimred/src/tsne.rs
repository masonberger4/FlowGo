//! Barnes-Hut t-SNE (van der Maaten 2014) with opt-SNE's automatic stopping
//! (Belkina et al. 2019), as FlowJo's tSNE platform runs it by default.

use crate::affinity::{Sparse, joint_probabilities};
use crate::knn::{Points, exact_knn};
use crate::quadtree::QuadTree;
use crate::rng::SplitMix64;

/// Points per unit of parallel work. Fixed, so partial sums are added in the
/// same order whatever the thread count, and a seed gives the same map on
/// every machine.
const CHUNK: usize = 1024;
/// opt-SNE ends early exaggeration when the relative KL change peaks; the
/// first iterations are noisy, so the peak is looked for after these.
const MIN_EXAGGERATION_ITERATIONS: usize = 20;
/// opt-SNE stops when the KL divergence falls by less than 1/5000 of itself
/// in one iteration (Belkina et al. 2019, X = 5000).
const OPT_SNE_STOP: f64 = 5000.0;
/// Iterations after early exaggeration before opt-SNE may stop, so the jump
/// at the switch is not read as convergence.
const MIN_FINAL_ITERATIONS: usize = 25;

/// How learning proceeds. FlowJo offers the same knobs.
#[derive(Debug, Clone, PartialEq)]
pub struct TsneSettings {
    /// Maximum iterations; FlowJo accepts 300 to 3000. Default 1000.
    pub iterations: usize,
    /// Effective number of neighbours; FlowJo accepts 2 to 100. Default 30.
    pub perplexity: f64,
    /// Gradient step ("eta"). `None` picks n / early exaggeration, at least
    /// 200, which is opt-SNE's rule and close to FlowJo's advice of 7% of
    /// the events.
    pub learning_rate: Option<f64>,
    /// opt-SNE: end early exaggeration and the run itself when the KL
    /// divergence stops improving. FlowJo selects it by default. When off,
    /// early exaggeration lasts `exaggeration_iterations` and the run lasts
    /// `iterations`.
    pub opt_sne: bool,
    /// Factor on P during early exaggeration. Default 12.
    pub early_exaggeration: f64,
    /// Length of early exaggeration, the cap when opt-SNE is on. Default 250.
    pub exaggeration_iterations: usize,
    /// Barnes-Hut accuracy: 0 is exact, larger is faster. Default 0.5.
    pub theta: f64,
    /// Seed of the starting map and the neighbour tree.
    pub seed: u64,
    /// Threads to use; 0 means one per core.
    pub threads: usize,
}

impl Default for TsneSettings {
    fn default() -> Self {
        Self {
            iterations: 1000,
            perplexity: 30.0,
            learning_rate: None,
            opt_sne: true,
            early_exaggeration: 12.0,
            exaggeration_iterations: 250,
            theta: 0.5,
            seed: 1,
            threads: 0,
        }
    }
}

/// Where a run is, passed to the progress callback once per iteration.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Progress {
    /// Iterations done, from 1.
    pub iteration: usize,
    /// The most the run will take.
    pub max_iterations: usize,
    /// Whether this iteration was in early exaggeration.
    pub early_exaggeration: bool,
    /// KL divergence of the map before this iteration's step.
    pub kl_divergence: f64,
}

/// A finished map.
#[derive(Debug, Clone, PartialEq)]
pub struct Embedding {
    /// One (TSNE_X, TSNE_Y) pair per input event, in input order.
    pub coords: Vec<[f32; 2]>,
    /// Iterations run.
    pub iterations: usize,
    /// Iterations of early exaggeration.
    pub exaggeration_iterations: usize,
    /// Final KL divergence.
    pub kl_divergence: f64,
}

/// Why a run did not finish.
#[derive(Debug, Clone, PartialEq)]
pub enum TsneError {
    /// `values.len()` is not a multiple of `dims`, or `dims` is 0.
    Shape {
        /// Values given.
        values: usize,
        /// Parameters per event.
        dims: usize,
    },
    /// t-SNE needs more than three times the perplexity in events.
    TooFewEvents {
        /// Events given.
        events: usize,
        /// The least that works at this perplexity.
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

impl std::fmt::Display for TsneError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Shape { values, dims } => {
                write!(f, "{values} values do not split into events of {dims} parameters")
            }
            Self::TooFewEvents { events, needed } => {
                write!(
                    f,
                    "t-SNE needs at least {needed} events at this perplexity; {events} given"
                )
            }
            Self::TooManyEvents(n) => write!(f, "{n} events is more than one t-SNE run can take"),
            Self::NonFinite { event, parameter } => {
                write!(
                    f,
                    "event {event} has a value that is not a number in parameter {parameter}"
                )
            }
            Self::Setting(what) => write!(f, "t-SNE setting out of range: {what}"),
            Self::Cancelled => write!(f, "t-SNE run cancelled"),
        }
    }
}

impl std::error::Error for TsneError {}

fn check(values: &[f32], dims: usize, s: &TsneSettings) -> Result<usize, TsneError> {
    if dims == 0 || values.len() % dims != 0 {
        return Err(TsneError::Shape {
            values: values.len(),
            dims,
        });
    }
    let n = values.len() / dims;
    if n >= u32::MAX as usize {
        return Err(TsneError::TooManyEvents(n));
    }
    if !(s.perplexity.is_finite() && s.perplexity >= 1.0) {
        return Err(TsneError::Setting("perplexity must be at least 1"));
    }
    if s.iterations == 0 {
        return Err(TsneError::Setting("iterations must be at least 1"));
    }
    if !(s.theta.is_finite() && s.theta >= 0.0) {
        return Err(TsneError::Setting("theta must be 0 or more"));
    }
    if !(s.early_exaggeration.is_finite() && s.early_exaggeration >= 1.0) {
        return Err(TsneError::Setting("early exaggeration must be at least 1"));
    }
    if let Some(lr) = s.learning_rate
        && !(lr.is_finite() && lr > 0.0)
    {
        return Err(TsneError::Setting("learning rate must be above 0"));
    }
    let needed = (3.0 * s.perplexity).floor() as usize + 1;
    if n < needed.max(2) {
        return Err(TsneError::TooFewEvents {
            events: n,
            needed: needed.max(2),
        });
    }
    if let Some(pos) = values.iter().position(|v| !v.is_finite()) {
        return Err(TsneError::NonFinite {
            event: pos / dims,
            parameter: pos % dims,
        });
    }
    Ok(n)
}

/// Maps events to two dimensions.
///
/// `values` holds the events row by row, `dims` parameters each, already on
/// the scale they are analysed on (FlowJo runs t-SNE on the transformed,
/// compensated values). `progress` is called after every iteration and
/// stops the run by returning `false`.
///
/// Memory beyond the input is about `(3 * perplexity) * 16` bytes per event
/// for the similarities, plus 64 bytes per event for the map, so 100,000
/// events at perplexity 30 take about 150 MB.
pub fn tsne(
    values: &[f32],
    dims: usize,
    settings: &TsneSettings,
    mut progress: impl FnMut(&Progress) -> bool,
) -> Result<Embedding, TsneError> {
    let n = check(values, dims, settings)?;
    let threads = match settings.threads {
        0 => std::thread::available_parallelism().map_or(1, |t| t.get()),
        t => t,
    };
    let k = ((3.0 * settings.perplexity).floor() as usize).min(n - 1).max(1);
    let points = Points { values, dims };
    let neighbors = exact_knn(points, k, settings.seed ^ 0x5EED, threads);
    let p = joint_probabilities(&neighbors, settings.perplexity, threads);
    drop(neighbors);
    let p_log_p = p.entropy_term();

    let mut rng = SplitMix64::new(settings.seed);
    let mut y: Vec<[f64; 2]> = (0..n)
        .map(|_| [rng.gaussian() * 1e-4, rng.gaussian() * 1e-4])
        .collect();
    let mut update = vec![[0.0f64; 2]; n];
    let mut gains = vec![[1.0f64; 2]; n];
    let mut attract = vec![[0.0f64; 2]; n];
    let mut repel = vec![[0.0f64; 2]; n];
    let mut tree = QuadTree::default();

    let lr = settings
        .learning_rate
        .unwrap_or_else(|| (n as f64 / settings.early_exaggeration).max(200.0));
    let max_iter = settings.iterations;
    let ee_cap = settings.exaggeration_iterations.min(max_iter);

    let mut exaggerating = ee_cap > 0;
    let mut ee_iterations = 0;
    let mut prev_kld = f64::NAN;
    let mut prev_rel = f64::NEG_INFINITY;
    let mut final_iterations = 0;
    let mut kld = f64::NAN;
    let mut done = 0;

    for iter in 0..max_iter {
        let exag = if exaggerating {
            settings.early_exaggeration
        } else {
            1.0
        };
        tree.rebuild(&y);
        let (z, p_log_q) = forces(&p, &y, &tree, settings.theta, threads, &mut attract, &mut repel);
        kld = p_log_p - p_log_q + z.ln();

        // Decide the phase from this iteration's KL divergence.
        let mut stop = false;
        if exaggerating {
            ee_iterations += 1;
            let rel = (prev_kld - kld) / prev_kld;
            let peaked = settings.opt_sne && iter >= MIN_EXAGGERATION_ITERATIONS && rel < prev_rel;
            if rel.is_finite() {
                prev_rel = rel;
            }
            if peaked || ee_iterations >= ee_cap {
                exaggerating = false;
            }
        } else {
            final_iterations += 1;
            if settings.opt_sne
                && final_iterations > MIN_FINAL_ITERATIONS
                && prev_kld - kld < kld / OPT_SNE_STOP
            {
                stop = true;
            }
        }
        prev_kld = kld;

        let momentum = if exag > 1.0 { 0.5 } else { 0.8 };
        let inv_z = 1.0 / z;
        for i in 0..n {
            for a in 0..2 {
                let grad = exag * attract[i][a] - repel[i][a] * inv_z;
                let g = &mut gains[i][a];
                *g = if (grad > 0.0) != (update[i][a] > 0.0) {
                    *g + 0.2
                } else {
                    (*g * 0.8).max(0.01)
                };
                update[i][a] = momentum * update[i][a] - lr * *g * grad;
                y[i][a] += update[i][a];
            }
        }
        let mut mean = [0.0; 2];
        for p in &y {
            mean[0] += p[0];
            mean[1] += p[1];
        }
        mean = [mean[0] / n as f64, mean[1] / n as f64];
        for p in &mut y {
            p[0] -= mean[0];
            p[1] -= mean[1];
        }

        done = iter + 1;
        let report = Progress {
            iteration: done,
            max_iterations: max_iter,
            early_exaggeration: exag > 1.0,
            kl_divergence: kld,
        };
        if !progress(&report) {
            return Err(TsneError::Cancelled);
        }
        if stop {
            break;
        }
    }

    Ok(Embedding {
        coords: y.iter().map(|p| [p[0] as f32, p[1] as f32]).collect(),
        iterations: done,
        exaggeration_iterations: ee_iterations,
        kl_divergence: kld,
    })
}

/// One chunk of points: its number and its slices of the two force arrays.
type Work<'a> = (usize, &'a mut [[f64; 2]], &'a mut [[f64; 2]]);

/// Fills the attractive force sum_j P_ij q_ij (y_i - y_j) and the
/// unnormalised repulsion of every point; returns Z = sum q_ij and
/// sum P_ij ln q_ij (unnormalised q), for the KL divergence.
fn forces(
    p: &Sparse,
    y: &[[f64; 2]],
    tree: &QuadTree,
    theta: f64,
    threads: usize,
    attract: &mut [[f64; 2]],
    repel: &mut [[f64; 2]],
) -> (f64, f64) {
    let mut buckets: Vec<Vec<Work<'_>>> = (0..threads).map(|_| Vec::new()).collect();
    for (c, (a, r)) in attract.chunks_mut(CHUNK).zip(repel.chunks_mut(CHUNK)).enumerate() {
        buckets[c % threads].push((c, a, r));
    }
    let mut partial: Vec<(usize, f64, f64)> = std::thread::scope(|scope| {
        let handles: Vec<_> = buckets
            .into_iter()
            .map(|bucket| {
                scope.spawn(move || {
                    let mut stack = Vec::new();
                    let mut out = Vec::with_capacity(bucket.len());
                    for (c, a, r) in bucket {
                        let mut z = 0.0;
                        let mut plq = 0.0;
                        for (off, (fa, fr)) in a.iter_mut().zip(r.iter_mut()).enumerate() {
                            let i = c * CHUNK + off;
                            let (cols, vals) = p.row(i);
                            let mut f = [0.0; 2];
                            for (&j, &pij) in cols.iter().zip(vals) {
                                let dx = y[i][0] - y[j as usize][0];
                                let dy = y[i][1] - y[j as usize][1];
                                let q = 1.0 / (1.0 + dx * dx + dy * dy);
                                let pq = f64::from(pij) * q;
                                f[0] += pq * dx;
                                f[1] += pq * dy;
                                plq += f64::from(pij) * q.ln();
                            }
                            *fa = f;
                            let (rf, rz) = tree.repulsion(y, i, theta, &mut stack);
                            *fr = rf;
                            z += rz;
                        }
                        out.push((c, z, plq));
                    }
                    out
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .collect()
    });
    partial.sort_unstable_by_key(|x| x.0);
    partial
        .iter()
        .fold((0.0, 0.0), |acc, x| (acc.0 + x.1, acc.1 + x.2))
}
