//! UMAP's spectral starting layout: the leading non-trivial eigenvectors of
//! the graph's normalised adjacency, component by component, with the
//! components placed apart, as umap-learn's `spectral_layout` and
//! `multi_component_layout` do. Eigenvectors come from subspace iteration
//! with a fixed iteration cap, so the result is repeatable.

use crate::fuzzy::Graph;
use crate::rng::SplitMix64;

/// Most subspace iterations per component.
const MAX_ITERATIONS: usize = 300;
/// Stop when no Rayleigh quotient moves more than this between iterations.
const TOLERANCE: f64 = 1e-7;
/// Above this many components the centroid placement would be quadratic;
/// umap-learn falls back to a random layout in hard cases and so does this.
const MAX_COMPONENTS: usize = 2000;

/// Connected components: a label per event, and the number of components.
fn components(g: &Graph) -> (Vec<u32>, usize) {
    let n = g.len();
    let mut label = vec![u32::MAX; n];
    let mut count = 0u32;
    let mut stack = Vec::new();
    for s in 0..n {
        if label[s] != u32::MAX {
            continue;
        }
        label[s] = count;
        stack.push(s);
        while let Some(i) = stack.pop() {
            for &j in g.row(i).0 {
                if label[j as usize] == u32::MAX {
                    label[j as usize] = count;
                    stack.push(j as usize);
                }
            }
        }
        count += 1;
    }
    (label, count as usize)
}

/// Spectral layout of one connected component, `dim` columns, row-major,
/// scaled so the largest absolute value is 1. `None` when it is too small.
fn component_layout(
    g: &Graph,
    members: &[u32],
    local: &[u32],
    dim: usize,
    rng: &mut SplitMix64,
    threads: usize,
) -> Option<Vec<f64>> {
    let m = members.len();
    if m <= dim + 1 {
        return None;
    }
    let deg: Vec<f64> = members
        .iter()
        .map(|&i| g.row(i as usize).1.iter().map(|&w| f64::from(w)).sum())
        .collect();
    let inv_sqrt: Vec<f64> = deg
        .iter()
        .map(|&d| if d > 0.0 { 1.0 / d.sqrt() } else { 0.0 })
        .collect();
    let mut trivial: Vec<f64> = deg.iter().map(|d| d.sqrt()).collect();
    normalise(&mut trivial);

    // y = (x + D^-1/2 A D^-1/2 x) / 2: same eigenvectors, spectrum in [0, 1].
    let apply = |x: &[f64], y: &mut [f64]| {
        let per = m.div_ceil(threads.max(1)).max(1);
        std::thread::scope(|scope| {
            for (part, out) in y.chunks_mut(per).enumerate() {
                let (inv_sqrt, x) = (&inv_sqrt, x);
                scope.spawn(move || {
                    for (r, yv) in out.iter_mut().enumerate() {
                        let li = part * per + r;
                        let (tails, ws) = g.row(members[li] as usize);
                        let mut s = 0.0;
                        for (&t, &w) in tails.iter().zip(ws) {
                            let lj = local[t as usize] as usize;
                            s += f64::from(w) * inv_sqrt[lj] * x[lj];
                        }
                        *yv = 0.5 * (x[li] + inv_sqrt[li] * s);
                    }
                });
            }
        });
    };

    let mut basis: Vec<Vec<f64>> = (0..dim)
        .map(|_| (0..m).map(|_| rng.gaussian()).collect())
        .collect();
    orthonormalise(&mut basis, &trivial);
    let mut next = vec![vec![0.0; m]; dim];
    let mut quotients = vec![f64::NAN; dim];
    for _ in 0..MAX_ITERATIONS {
        let mut moved = 0.0f64;
        for (q, (x, y)) in quotients.iter_mut().zip(basis.iter().zip(next.iter_mut())) {
            apply(x, y);
            let r = dot(x, y);
            moved = moved.max((r - *q).abs());
            *q = r;
        }
        std::mem::swap(&mut basis, &mut next);
        orthonormalise(&mut basis, &trivial);
        if moved < TOLERANCE {
            break;
        }
    }
    // Largest eigenvalue first, as umap-learn orders its columns.
    let mut order: Vec<usize> = (0..dim).collect();
    order.sort_by(|&a, &b| quotients[b].total_cmp(&quotients[a]));
    let mut out = vec![0.0; m * dim];
    for (c, &o) in order.iter().enumerate() {
        for (i, v) in basis[o].iter().enumerate() {
            out[i * dim + c] = *v;
        }
    }
    let max = out.iter().fold(0.0f64, |a, v| a.max(v.abs()));
    if !(max.is_finite() && max > 0.0) {
        return None;
    }
    out.iter_mut().for_each(|v| *v /= max);
    Some(out)
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn normalise(v: &mut [f64]) {
    let n = dot(v, v).sqrt();
    if n > 0.0 {
        v.iter_mut().for_each(|x| *x /= n);
    }
}

/// Modified Gram-Schmidt, after removing the trivial eigenvector.
fn orthonormalise(basis: &mut [Vec<f64>], trivial: &[f64]) {
    for k in 0..basis.len() {
        let (done, rest) = basis.split_at_mut(k);
        let v = &mut rest[0];
        for u in std::iter::once(trivial).chain(done.iter().map(Vec::as_slice)) {
            let p = dot(v, u);
            v.iter_mut().zip(u).for_each(|(x, y)| *x -= p * y);
        }
        normalise(v);
    }
}

/// Top `dim` principal axes of `rows` (row-major, `width` wide), by power
/// iteration on the covariance with deflation. Used to place components
/// apart by where their events sit in the data.
fn principal_axes(rows: &[f64], width: usize, dim: usize, rng: &mut SplitMix64) -> Vec<Vec<f64>> {
    let count = rows.len() / width;
    let mean: Vec<f64> = (0..width)
        .map(|d| rows.iter().skip(d).step_by(width).sum::<f64>() / count as f64)
        .collect();
    let mut cov = vec![0.0; width * width];
    for r in rows.chunks(width) {
        for a in 0..width {
            for b in 0..width {
                cov[a * width + b] += (r[a] - mean[a]) * (r[b] - mean[b]);
            }
        }
    }
    let mut axes: Vec<Vec<f64>> = Vec::new();
    for _ in 0..dim {
        let mut v: Vec<f64> = (0..width).map(|_| rng.gaussian()).collect();
        for _ in 0..200 {
            for u in &axes {
                let p = dot(&v, u);
                v.iter_mut().zip(u).for_each(|(x, y)| *x -= p * y);
            }
            normalise(&mut v);
            v = (0..width)
                .map(|a| dot(&cov[a * width..(a + 1) * width], &v))
                .collect();
        }
        for u in &axes {
            let p = dot(&v, u);
            v.iter_mut().zip(u).for_each(|(x, y)| *x -= p * y);
        }
        normalise(&mut v);
        axes.push(v);
    }
    axes
}

/// The starting layout, `n * dim` values, or `None` to start at random.
/// `values` are the input events (`width` parameters each), used only to
/// place separate components apart.
pub(crate) fn spectral_init(
    g: &Graph,
    values: &[f32],
    width: usize,
    dim: usize,
    rng: &mut SplitMix64,
    threads: usize,
) -> Option<Vec<f64>> {
    let n = g.len();
    let (label, count) = components(g);
    if count > MAX_COMPONENTS {
        return None;
    }
    let mut members: Vec<Vec<u32>> = vec![Vec::new(); count];
    let mut local = vec![0u32; n];
    for (i, &c) in label.iter().enumerate() {
        local[i] = members[c as usize].len() as u32;
        members[c as usize].push(i as u32);
    }

    // Where each component goes, and how large it may be.
    let (meta, range) = if count == 1 {
        (vec![0.0; dim], 1.0)
    } else {
        let mut centroids = vec![0.0; count * width];
        for (i, &c) in label.iter().enumerate() {
            for d in 0..width {
                centroids[c as usize * width + d] += f64::from(values[i * width + d]);
            }
        }
        for (c, m) in members.iter().enumerate() {
            centroids[c * width..(c + 1) * width]
                .iter_mut()
                .for_each(|v| *v /= m.len() as f64);
        }
        let axes = principal_axes(&centroids, width, dim, rng);
        let mut meta: Vec<f64> = centroids
            .chunks(width)
            .flat_map(|r| axes.iter().map(move |a| dot(r, a)))
            .collect();
        // Separate components whose centroids project onto the same point.
        for v in meta.iter_mut() {
            *v += rng.gaussian() * 1e-6;
        }
        let max = meta.iter().fold(0.0f64, |a, v| a.max(v.abs()));
        if max > 0.0 {
            meta.iter_mut().for_each(|v| *v /= max);
        }
        let mut closest = f64::INFINITY;
        for a in 0..count {
            for b in a + 1..count {
                let d: f64 = (0..dim)
                    .map(|k| (meta[a * dim + k] - meta[b * dim + k]).powi(2))
                    .sum();
                closest = closest.min(d.sqrt());
            }
        }
        (meta, closest / 2.0)
    };

    let mut out = vec![0.0; n * dim];
    for (c, m) in members.iter().enumerate() {
        let layout = component_layout(g, m, &local, dim, rng, threads)
            .unwrap_or_else(|| (0..m.len() * dim).map(|_| rng.next_f64() * 2.0 - 1.0).collect());
        for (li, &i) in m.iter().enumerate() {
            for k in 0..dim {
                out[i as usize * dim + k] = layout[li * dim + k] * range + meta[c * dim + k];
            }
        }
    }
    out.iter().all(|v| v.is_finite()).then_some(out)
}
