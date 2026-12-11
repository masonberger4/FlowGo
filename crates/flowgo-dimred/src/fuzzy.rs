//! UMAP's fuzzy neighbour graph and its output curve, as umap-learn builds
//! them (McInnes, Healy and Melville 2018).

use crate::knn::Neighbors;

/// A symmetric weighted graph in compressed rows: row `i` is
/// `tails[offsets[i]..offsets[i + 1]]`, sorted, with `weights` alongside.
#[derive(Debug)]
pub(crate) struct Graph {
    pub(crate) offsets: Vec<usize>,
    pub(crate) tails: Vec<u32>,
    pub(crate) weights: Vec<f32>,
}

impl Graph {
    pub(crate) fn len(&self) -> usize {
        self.offsets.len() - 1
    }

    pub(crate) fn row(&self, i: usize) -> (&[u32], &[f32]) {
        let r = self.offsets[i]..self.offsets[i + 1];
        (&self.tails[r.clone()], &self.weights[r])
    }
}

/// umap-learn's SMOOTH_K_TOLERANCE and MIN_K_DIST_SCALE.
const TOLERANCE: f64 = 1e-5;
const MIN_K_DIST_SCALE: f64 = 1e-3;

/// Distance to the nearest neighbour (`rho`) and the bandwidth (`sigma`)
/// that makes the memberships of one event's neighbours sum to
/// log2(`n_neighbors`), with local connectivity 1. `dist` excludes the
/// event itself, which umap-learn counts in `n_neighbors` and in the mean.
fn smooth(dist: &[f64], n_neighbors: usize, mean_all: f64) -> (f64, f64) {
    let rho = dist.iter().copied().find(|&d| d > 0.0).unwrap_or(0.0);
    let target = (n_neighbors as f64).log2();
    let (mut lo, mut hi, mut mid) = (0.0f64, f64::INFINITY, 1.0f64);
    for _ in 0..64 {
        let psum: f64 = dist
            .iter()
            .map(|&d| {
                let e = d - rho;
                if e > 0.0 { (-e / mid).exp() } else { 1.0 }
            })
            .sum();
        if (psum - target).abs() < TOLERANCE {
            break;
        }
        if psum > target {
            hi = mid;
            mid = (lo + hi) / 2.0;
        } else {
            lo = mid;
            mid = if hi.is_infinite() {
                mid * 2.0
            } else {
                (lo + hi) / 2.0
            };
        }
    }
    let floor = if rho > 0.0 {
        MIN_K_DIST_SCALE * dist.iter().sum::<f64>() / n_neighbors as f64
    } else {
        MIN_K_DIST_SCALE * mean_all
    };
    (rho, mid.max(floor))
}

/// The fuzzy union of every event's neighbourhood: directed memberships
/// `exp(-(d - rho) / sigma)`, then `w = a + b - a * b` over both directions.
pub(crate) fn fuzzy_graph(nb: &Neighbors, threads: usize) -> Graph {
    let k = nb.k;
    let n = nb.idx.len() / k;
    let mean_all = nb.dist2.iter().map(|d| d.sqrt()).sum::<f64>() / (n as f64 * (k + 1) as f64);

    // Directed memberships, row by row, in parallel.
    let mut directed = vec![0.0f32; n * k];
    let per = n.div_ceil(threads.max(1)).max(1);
    std::thread::scope(|scope| {
        for (part, out) in directed.chunks_mut(per * k).enumerate() {
            scope.spawn(move || {
                let mut dist = vec![0.0f64; k];
                for (r, row) in out.chunks_mut(k).enumerate() {
                    let i = part * per + r;
                    for (d, d2) in dist.iter_mut().zip(&nb.dist2[i * k..(i + 1) * k]) {
                        *d = d2.sqrt();
                    }
                    let (rho, sigma) = smooth(&dist, k + 1, mean_all);
                    for (w, &d) in row.iter_mut().zip(&dist) {
                        let e = d - rho;
                        *w = if e <= 0.0 { 1.0 } else { (-e / sigma).exp() as f32 };
                    }
                }
            });
        }
    });

    let weight_of = |i: usize, j: u32| -> f32 {
        let row = &nb.idx[i * k..(i + 1) * k];
        row.iter()
            .position(|&t| t == j)
            .map_or(0.0, |p| directed[i * k + p])
    };

    // Edges i -> j whose reverse j -> i is not a neighbour edge.
    let mut extra: Vec<(u32, u32, f32)> = Vec::new();
    for i in 0..n {
        for p in 0..k {
            let j = nb.idx[i * k + p];
            if weight_of(j as usize, i as u32) == 0.0 && directed[i * k + p] > 0.0 {
                extra.push((j, i as u32, directed[i * k + p]));
            }
        }
    }
    extra.sort_unstable_by_key(|e| (e.0, e.1));

    let mut offsets = Vec::with_capacity(n + 1);
    let mut tails = Vec::with_capacity(n * k + extra.len());
    let mut weights = Vec::with_capacity(n * k + extra.len());
    let mut row: Vec<(u32, f32)> = Vec::with_capacity(2 * k);
    let mut e = 0;
    offsets.push(0);
    for i in 0..n {
        row.clear();
        for p in 0..k {
            let j = nb.idx[i * k + p];
            let a = directed[i * k + p];
            let b = weight_of(j as usize, i as u32);
            let w = a + b - a * b;
            if w > 0.0 {
                row.push((j, w));
            }
        }
        while e < extra.len() && extra[e].0 as usize == i {
            row.push((extra[e].1, extra[e].2));
            e += 1;
        }
        row.sort_unstable_by_key(|t| t.0);
        row.dedup_by_key(|t| t.0);
        for &(j, w) in &row {
            tails.push(j);
            weights.push(w);
        }
        offsets.push(tails.len());
    }
    Graph {
        offsets,
        tails,
        weights,
    }
}

/// Fits `1 / (1 + a x^(2b))` to umap-learn's target curve (1 up to
/// `min_dist`, then `exp(-(x - min_dist) / spread)`) on 300 points in
/// `[0, 3 spread]`, by least squares from (1, 1), as umap-learn's
/// `find_ab_params` does with SciPy's `curve_fit`.
pub(crate) fn find_ab(spread: f64, min_dist: f64) -> (f64, f64) {
    let xs: Vec<f64> = (0..300).map(|i| 3.0 * spread * i as f64 / 299.0).collect();
    let ys: Vec<f64> = xs
        .iter()
        .map(|&x| {
            if x < min_dist {
                1.0
            } else {
                (-(x - min_dist) / spread).exp()
            }
        })
        .collect();
    let cost = |a: f64, b: f64| -> f64 {
        xs.iter()
            .zip(&ys)
            .map(|(&x, &y)| {
                let r = 1.0 / (1.0 + a * x.powf(2.0 * b)) - y;
                r * r
            })
            .sum()
    };
    // Levenberg-Marquardt on two parameters.
    let (mut a, mut b) = (1.0f64, 1.0f64);
    let mut lambda = 1e-3;
    let mut c = cost(a, b);
    for _ in 0..500 {
        let (mut jtj, mut jtr) = ([[0.0f64; 2]; 2], [0.0f64; 2]);
        for (&x, &y) in xs.iter().zip(&ys) {
            if x == 0.0 {
                continue;
            }
            let p = x.powf(2.0 * b);
            let den = 1.0 + a * p;
            let r = 1.0 / den - y;
            let ga = -p / (den * den);
            let gb = -a * p * 2.0 * x.ln() / (den * den);
            jtj[0][0] += ga * ga;
            jtj[0][1] += ga * gb;
            jtj[1][1] += gb * gb;
            jtr[0] += ga * r;
            jtr[1] += gb * r;
        }
        let m00 = jtj[0][0] * (1.0 + lambda);
        let m11 = jtj[1][1] * (1.0 + lambda);
        let det = m00 * m11 - jtj[0][1] * jtj[0][1];
        if det == 0.0 || !det.is_finite() {
            break;
        }
        let da = -(m11 * jtr[0] - jtj[0][1] * jtr[1]) / det;
        let db = -(m00 * jtr[1] - jtj[0][1] * jtr[0]) / det;
        let (na, nb) = (a + da, b + db);
        let nc = if na > 0.0 && nb > 0.0 {
            cost(na, nb)
        } else {
            f64::INFINITY
        };
        if nc < c {
            let done = (c - nc) <= 1e-15 * c.max(1e-300) || (da.abs() + db.abs()) < 1e-12;
            a = na;
            b = nb;
            c = nc;
            lambda *= 0.3;
            if done {
                break;
            }
        } else {
            lambda *= 10.0;
            if lambda > 1e12 {
                break;
            }
        }
    }
    (a, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ab_matches_umap_learn() {
        // umap-learn's values for its own default, min_dist 0.1, spread 1.
        let (a, b) = find_ab(1.0, 0.1);
        assert!((a - 1.576_943).abs() < 2e-3, "a = {a}");
        assert!((b - 0.895_061).abs() < 2e-3, "b = {b}");
    }

    #[test]
    fn smooth_hits_log2_k() {
        let dist = [1.0, 1.5, 2.0, 2.5, 3.0, 4.0];
        let (rho, sigma) = smooth(&dist, 7, 2.0);
        assert_eq!(rho, 1.0);
        let psum: f64 = dist.iter().map(|d| (-(d - rho) / sigma).exp()).sum();
        assert!((psum - 7f64.log2()).abs() < 1e-4);
    }
}
