//! Exact k nearest neighbours with a vantage-point tree (Yianilos 1993), the
//! "vantage point tree" choice of FlowJo's KNN algorithm.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use crate::rng::SplitMix64;

const NONE: u32 = u32::MAX;

/// The `k` nearest neighbours of every event, nearest first, self excluded.
#[derive(Debug)]
pub(crate) struct Neighbors {
    pub(crate) k: usize,
    /// `n * k` event indices; row `i` is `idx[i * k..(i + 1) * k]`.
    pub(crate) idx: Vec<u32>,
    /// Squared Euclidean distances, laid out like `idx`.
    pub(crate) dist2: Vec<f64>,
}

/// Row-major events, `dims` values each.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Points<'a> {
    pub(crate) values: &'a [f32],
    pub(crate) dims: usize,
}

impl Points<'_> {
    pub(crate) fn len(&self) -> usize {
        self.values.len() / self.dims
    }

    fn row(&self, i: u32) -> &[f32] {
        let start = i as usize * self.dims;
        &self.values[start..start + self.dims]
    }

    pub(crate) fn dist2(&self, a: u32, b: u32) -> f64 {
        self.row(a)
            .iter()
            .zip(self.row(b))
            .map(|(x, y)| {
                let d = f64::from(*x) - f64::from(*y);
                d * d
            })
            .sum()
    }
}

#[derive(Debug, Clone, Copy)]
struct Node {
    point: u32,
    /// Points under `inner` are no farther than this from `point`, points
    /// under `outer` no nearer.
    radius: f64,
    inner: u32,
    outer: u32,
}

struct VpTree<'a> {
    points: Points<'a>,
    nodes: Vec<Node>,
    root: u32,
}

impl<'a> VpTree<'a> {
    fn build(points: Points<'a>, seed: u64) -> Self {
        let n = points.len();
        let mut items: Vec<u32> = (0..n as u32).collect();
        let mut scratch: Vec<(f64, u32)> = Vec::with_capacity(n);
        let mut nodes = Vec::with_capacity(n);
        let mut rng = SplitMix64::new(seed);
        let root = Self::build_range(points, &mut items, &mut scratch, &mut nodes, &mut rng, 0, n);
        Self { points, nodes, root }
    }

    fn build_range(
        points: Points<'_>,
        items: &mut [u32],
        scratch: &mut Vec<(f64, u32)>,
        nodes: &mut Vec<Node>,
        rng: &mut SplitMix64,
        lo: usize,
        hi: usize,
    ) -> u32 {
        if lo >= hi {
            return NONE;
        }
        let pick = lo + rng.below((hi - lo) as u64) as usize;
        items.swap(lo, pick);
        let vantage = items[lo];
        let id = nodes.len() as u32;
        nodes.push(Node {
            point: vantage,
            radius: 0.0,
            inner: NONE,
            outer: NONE,
        });
        if hi - lo == 1 {
            return id;
        }
        // Split the rest at the median distance from the vantage point.
        let mid = (lo + 1 + hi) / 2;
        scratch.clear();
        scratch.extend(items[lo + 1..hi].iter().map(|&p| (points.dist2(vantage, p), p)));
        let nth = mid - (lo + 1);
        scratch.select_nth_unstable_by(nth, |a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let radius = scratch[nth].0.sqrt();
        for (slot, &(_, p)) in items[lo + 1..hi].iter_mut().zip(scratch.iter()) {
            *slot = p;
        }
        let inner = Self::build_range(points, items, scratch, nodes, rng, lo + 1, mid);
        let outer = Self::build_range(points, items, scratch, nodes, rng, mid, hi);
        let node = &mut nodes[id as usize];
        node.radius = radius;
        node.inner = inner;
        node.outer = outer;
        id
    }

    /// The `k` nearest to `target`, excluding `target` itself.
    fn search(&self, target: u32, k: usize, heap: &mut BinaryHeap<Cand>, out: &mut [(f64, u32)]) {
        heap.clear();
        let mut tau = f64::INFINITY;
        let mut stack = vec![self.root];
        while let Some(id) = stack.pop() {
            if id == NONE {
                continue;
            }
            let node = self.nodes[id as usize];
            let d2 = self.points.dist2(target, node.point);
            let d = d2.sqrt();
            if node.point != target && d <= tau {
                heap.push(Cand(d2, node.point));
                if heap.len() > k {
                    heap.pop();
                }
                if heap.len() == k {
                    tau = heap.peek().map_or(f64::INFINITY, |c| c.0.sqrt());
                }
            }
            // Visit the nearer side last so it is popped first.
            if d < node.radius {
                if d + tau >= node.radius {
                    stack.push(node.outer);
                }
                if d - tau <= node.radius {
                    stack.push(node.inner);
                }
            } else {
                if d - tau <= node.radius {
                    stack.push(node.inner);
                }
                if d + tau >= node.radius {
                    stack.push(node.outer);
                }
            }
        }
        let mut found: Vec<Cand> = heap.drain().collect();
        found.sort_unstable();
        for (slot, c) in out.iter_mut().zip(found) {
            *slot = (c.0, c.1);
        }
    }
}

/// A candidate neighbour, ordered by distance and then index so ties are
/// broken the same way every time.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Cand(f64, u32);

impl Eq for Cand {}

impl PartialOrd for Cand {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Cand {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0).then(self.1.cmp(&other.1))
    }
}

/// Exact `k` nearest neighbours of every point. `k` must be below the number
/// of points. Queries run on `threads` threads; the result does not depend
/// on the thread count.
pub(crate) fn exact_knn(points: Points<'_>, k: usize, seed: u64, threads: usize) -> Neighbors {
    let n = points.len();
    let tree = VpTree::build(points, seed);
    let mut pairs = vec![(0.0f64, 0u32); n * k];
    let per = n.div_ceil(threads.max(1)).max(1);
    std::thread::scope(|scope| {
        for (part, rows) in pairs.chunks_mut(per * k).enumerate() {
            let tree = &tree;
            scope.spawn(move || {
                let mut heap = BinaryHeap::with_capacity(k + 1);
                for (r, out) in rows.chunks_mut(k).enumerate() {
                    tree.search((part * per + r) as u32, k, &mut heap, out);
                }
            });
        }
    });
    let (dist2, idx) = pairs.into_iter().unzip();
    Neighbors { k, idx, dist2 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_brute_force() {
        let mut rng = SplitMix64::new(3);
        let dims = 5;
        let n = 700;
        // Rounded values so there are duplicates and distance ties.
        let values: Vec<f32> = (0..n * dims)
            .map(|_| (rng.gaussian() * 3.0).round() as f32)
            .collect();
        let points = Points {
            values: &values,
            dims,
        };
        let k = 12;
        for threads in [1, 3] {
            let nb = exact_knn(points, k, 11, threads);
            for i in 0..n as u32 {
                let mut all: Vec<Cand> = (0..n as u32)
                    .filter(|&j| j != i)
                    .map(|j| Cand(points.dist2(i, j), j))
                    .collect();
                all.sort_unstable();
                let row = i as usize * k..(i as usize + 1) * k;
                let want: Vec<f64> = all[..k].iter().map(|c| c.0).collect();
                assert_eq!(nb.dist2[row.clone()], want[..], "point {i}");
                for (&j, &d) in nb.idx[row.clone()].iter().zip(&nb.dist2[row]) {
                    assert_ne!(j, i);
                    assert_eq!(points.dist2(i, j), d);
                }
            }
        }
    }
}
