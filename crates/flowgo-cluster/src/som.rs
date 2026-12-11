//! The self-organizing map, trained the way FlowSOM's `SOM` function trains
//! it: online updates of a rectangular grid of nodes, a learning rate that
//! falls linearly from `alpha.0` to `alpha.1`, and a neighbourhood that is
//! every node within a Chebyshev grid distance that shrinks linearly from
//! `radius.0` to `radius.1`.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::rng::Rng;
use crate::{ClusterError, Events};

/// How often (in training steps or mapped events) the cancel flag is read.
const CHECK_EVERY: usize = 4096;

/// Options of [`Som::train`]. The defaults are FlowSOM's.
#[derive(Debug, Clone, PartialEq)]
pub struct SomOptions {
    /// Grid width (FlowSOM `xdim`, default 10).
    pub xdim: usize,
    /// Grid height (FlowSOM `ydim`, default 10).
    pub ydim: usize,
    /// Passes over the data (FlowSOM `rlen`, default 10).
    pub rlen: usize,
    /// Learning rate at the start and at the end (default 0.05 to 0.01).
    pub alpha: (f64, f64),
    /// Neighbourhood radius at the start and the end, in grid steps. `None`
    /// takes FlowSOM's default: the 0.67 quantile of all grid distances, to 0.
    pub radius: Option<(f64, f64)>,
    /// Scale each parameter to mean 0 and standard deviation 1 before
    /// training (FlowSOM `scale`, default false).
    pub scale: bool,
    /// Seed of the random choices (starting nodes, event order).
    pub seed: u64,
}

impl Default for SomOptions {
    fn default() -> Self {
        Self {
            xdim: 10,
            ydim: 10,
            rlen: 10,
            alpha: (0.05, 0.01),
            radius: None,
            scale: false,
            seed: 42,
        }
    }
}

/// A trained map: one code vector per node.
#[derive(Debug, Clone, PartialEq)]
pub struct Som {
    xdim: usize,
    ydim: usize,
    dims: usize,
    /// Node-major: node `n` is `codes[n * dims..(n + 1) * dims]`, in the
    /// scaled space when `scaling` is set.
    codes: Vec<f64>,
    /// Mean and standard deviation per parameter, when the map was trained
    /// on scaled data.
    scaling: Option<Vec<(f64, f64)>>,
}

fn cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|c| c.load(Ordering::Relaxed))
}

/// Chebyshev distance between two nodes of an `xdim`-wide grid, with x
/// varying fastest (R's `expand.grid` order).
fn grid_distance(xdim: usize, a: usize, b: usize) -> f64 {
    let (ax, ay) = (a % xdim, a / xdim);
    let (bx, by) = (b % xdim, b / xdim);
    ax.abs_diff(bx).max(ay.abs_diff(by)) as f64
}

/// R's default (type 7) quantile.
fn quantile7(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let h = (sorted.len() - 1) as f64 * p;
    let lo = h.floor() as usize;
    let hi = (lo + 1).min(sorted.len() - 1);
    sorted[lo] + (h - lo as f64) * (sorted[hi] - sorted[lo])
}

fn squared_distance(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| (x - y) * (x - y)).sum()
}

impl Som {
    /// Trains a map on `events`. Set `cancel` to stop early with
    /// [`ClusterError::Cancelled`].
    pub fn train(
        events: &Events<'_>,
        options: &SomOptions,
        cancel: Option<&AtomicBool>,
    ) -> Result<Self, ClusterError> {
        let SomOptions {
            xdim,
            ydim,
            rlen,
            alpha,
            radius,
            scale,
            seed,
        } = *options;
        if xdim == 0 || ydim == 0 {
            return Err(ClusterError::BadOption(
                "the grid needs at least one node in each direction",
            ));
        }
        if rlen == 0 {
            return Err(ClusterError::BadOption("training needs at least one pass"));
        }
        if !(alpha.0.is_finite() && alpha.1.is_finite() && alpha.0 > 0.0 && alpha.1 >= 0.0) {
            return Err(ClusterError::BadOption(
                "learning rates must be finite and positive",
            ));
        }
        let nodes = xdim * ydim;
        let n = events.len();
        if n < nodes {
            return Err(ClusterError::TooFewEvents { events: n, nodes });
        }
        let dims = events.dims();

        let scaling = scale.then(|| column_scaling(events));

        let grid: Vec<f64> = (0..nodes)
            .flat_map(|a| (0..nodes).map(move |b| grid_distance(xdim, a, b)))
            .collect();
        let (r0, r1) = match radius {
            Some(r) if r.0.is_finite() && r.1.is_finite() && r.0 >= r.1 && r.1 >= 0.0 => r,
            Some(_) => {
                return Err(ClusterError::BadOption(
                    "the radius must shrink and stay at or above 0",
                ));
            }
            None => {
                let mut sorted = grid.clone();
                sorted.sort_by(f64::total_cmp);
                (quantile7(&sorted, 0.67), 0.0)
            }
        };

        let mut rng = Rng::new(seed);
        let mut event = vec![0.0; dims];
        let mut codes = Vec::with_capacity(nodes * dims);
        for i in rng.sample(n, nodes) {
            events.event_into(i, &mut event);
            apply_scaling(scaling.as_deref(), &mut event);
            codes.extend_from_slice(&event);
        }

        let niter = rlen.saturating_mul(n);
        let step = (r0 - r1) / niter as f64;
        let mut threshold = r0;
        for k in 0..niter {
            if k % CHECK_EVERY == 0 && cancelled(cancel) {
                return Err(ClusterError::Cancelled);
            }
            events.event_into(rng.below(n), &mut event);
            apply_scaling(scaling.as_deref(), &mut event);
            let winner = nearest(&codes, dims, &event);
            if threshold < 1.0 {
                threshold = 0.5;
            }
            let rate = alpha.0 - (alpha.0 - alpha.1) * k as f64 / niter as f64;
            let row = &grid[winner * nodes..(winner + 1) * nodes];
            for (node, &d) in row.iter().enumerate() {
                if d > threshold {
                    continue;
                }
                let code = &mut codes[node * dims..(node + 1) * dims];
                for (c, x) in code.iter_mut().zip(&event) {
                    *c += rate * (x - *c);
                }
            }
            threshold -= step;
        }

        Ok(Self {
            xdim,
            ydim,
            dims,
            codes,
            scaling,
        })
    }

    /// Grid width.
    pub fn xdim(&self) -> usize {
        self.xdim
    }

    /// Grid height.
    pub fn ydim(&self) -> usize {
        self.ydim
    }

    /// Number of nodes.
    pub fn nodes(&self) -> usize {
        self.xdim * self.ydim
    }

    /// Number of parameters.
    pub fn dims(&self) -> usize {
        self.dims
    }

    /// Grid position (x, y) of a node, from 0.
    pub fn position(&self, node: usize) -> (usize, usize) {
        (node % self.xdim, node / self.xdim)
    }

    /// Code vector of a node in the space it was trained in (scaled when
    /// the map was trained with `scale`).
    pub fn code(&self, node: usize) -> &[f64] {
        &self.codes[node * self.dims..(node + 1) * self.dims]
    }

    /// Code vector of a node on the data's own scale.
    pub fn code_unscaled(&self, node: usize) -> Vec<f64> {
        let mut code = self.code(node).to_vec();
        if let Some(s) = &self.scaling {
            for (c, &(mean, sd)) in code.iter_mut().zip(s) {
                *c = *c * sd + mean;
            }
        }
        code
    }

    /// The node nearest to each event, written to `out` (one entry per
    /// event). Events can be mapped in blocks, so the whole sample need not
    /// be in memory at once.
    pub fn map_into(
        &self,
        events: &Events<'_>,
        out: &mut [u32],
        cancel: Option<&AtomicBool>,
    ) -> Result<(), ClusterError> {
        if events.dims() != self.dims {
            return Err(ClusterError::DimensionMismatch {
                expected: self.dims,
                found: events.dims(),
            });
        }
        if out.len() != events.len() {
            return Err(ClusterError::BadOption(
                "the output must have one entry per event",
            ));
        }
        let mut event = vec![0.0; self.dims];
        for (i, o) in out.iter_mut().enumerate() {
            if i % CHECK_EVERY == 0 && cancelled(cancel) {
                return Err(ClusterError::Cancelled);
            }
            events.event_into(i, &mut event);
            apply_scaling(self.scaling.as_deref(), &mut event);
            *o = nearest(&self.codes, self.dims, &event) as u32;
        }
        Ok(())
    }

    /// The node nearest to each event.
    pub fn map(&self, events: &Events<'_>, cancel: Option<&AtomicBool>) -> Result<Vec<u32>, ClusterError> {
        let mut out = vec![0; events.len()];
        self.map_into(events, &mut out, cancel)?;
        Ok(out)
    }
}

/// Index of the code nearest to `event` (Euclidean; the first on a tie).
fn nearest(codes: &[f64], dims: usize, event: &[f64]) -> usize {
    let mut best = 0;
    let mut best_d = f64::INFINITY;
    for (node, code) in codes.chunks_exact(dims).enumerate() {
        let d = squared_distance(code, event);
        if d < best_d {
            best_d = d;
            best = node;
        }
    }
    best
}

/// Mean and sample standard deviation of each column (R's `scale`). A
/// column with no spread keeps a divisor of 1.
fn column_scaling(events: &Events<'_>) -> Vec<(f64, f64)> {
    let n = events.len() as f64;
    let mut event = vec![0.0; events.dims()];
    let mut sum = vec![0.0; events.dims()];
    for i in 0..events.len() {
        events.event_into(i, &mut event);
        for (s, x) in sum.iter_mut().zip(&event) {
            *s += x;
        }
    }
    let means: Vec<f64> = sum.iter().map(|s| s / n).collect();
    let mut ss = vec![0.0; events.dims()];
    for i in 0..events.len() {
        events.event_into(i, &mut event);
        for ((s, x), m) in ss.iter_mut().zip(&event).zip(&means) {
            *s += (x - m) * (x - m);
        }
    }
    means
        .into_iter()
        .zip(ss)
        .map(|(m, s)| {
            let sd = if n > 1.0 { (s / (n - 1.0)).sqrt() } else { 0.0 };
            (m, if sd > 0.0 { sd } else { 1.0 })
        })
        .collect()
}

fn apply_scaling(scaling: Option<&[(f64, f64)]>, event: &mut [f64]) {
    if let Some(s) = scaling {
        for (x, &(mean, sd)) in event.iter_mut().zip(s) {
            *x = (*x - mean) / sd;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_distance_is_chebyshev() {
        // 3-wide grid: node 0 is (0,0), node 8 is (2,2), node 5 is (2,1).
        assert_eq!(grid_distance(3, 0, 8), 2.0);
        assert_eq!(grid_distance(3, 0, 5), 2.0);
        assert_eq!(grid_distance(3, 4, 0), 1.0);
    }

    #[test]
    fn default_radius_matches_flowsom_for_10_by_10() {
        // FlowSOM: quantile(dist(expand.grid(1:10, 1:10), "maximum"), 0.67) is 6 (checked with numpy, type 7 like R).
        let grid: Vec<f64> = (0..100)
            .flat_map(|a| (0..100).map(move |b| grid_distance(10, a, b)))
            .collect();
        let mut s = grid;
        s.sort_by(f64::total_cmp);
        assert_eq!(quantile7(&s, 0.67), 6.0);
    }

    #[test]
    fn quantile_interpolates() {
        assert_eq!(quantile7(&[0.0, 10.0], 0.25), 2.5);
    }
}
