//! The minimal spanning tree of the map's nodes (Euclidean distance between
//! code vectors), which FlowSOM draws as its tree of nodes.

use crate::Som;

/// One edge of the tree: two nodes and the distance between their codes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Edge {
    /// One node.
    pub a: usize,
    /// The other node.
    pub b: usize,
    /// Euclidean distance between the two code vectors.
    pub distance: f64,
}

/// The minimal spanning tree of `som`'s nodes (Prim's algorithm); it has
/// one edge fewer than the map has nodes.
pub fn minimal_spanning_tree(som: &Som) -> Vec<Edge> {
    let n = som.nodes();
    let dist = |a: usize, b: usize| -> f64 {
        som.code(a)
            .iter()
            .zip(som.code(b))
            .map(|(x, y)| (x - y) * (x - y))
            .sum::<f64>()
            .sqrt()
    };
    let mut in_tree = vec![false; n];
    let mut best = vec![f64::INFINITY; n];
    let mut from = vec![0usize; n];
    let mut edges = Vec::with_capacity(n.saturating_sub(1));
    if n == 0 {
        return edges;
    }
    in_tree[0] = true;
    for (j, b) in best.iter_mut().enumerate().skip(1) {
        *b = dist(0, j);
    }
    for _ in 1..n {
        let mut next = usize::MAX;
        let mut next_d = f64::INFINITY;
        for j in 0..n {
            if !in_tree[j] && best[j] < next_d {
                next_d = best[j];
                next = j;
            }
        }
        if next == usize::MAX {
            break;
        }
        in_tree[next] = true;
        edges.push(Edge {
            a: from[next],
            b: next,
            distance: next_d,
        });
        for j in 0..n {
            if !in_tree[j] {
                let d = dist(next, j);
                if d < best[j] {
                    best[j] = d;
                    from[j] = next;
                }
            }
        }
    }
    edges
}
