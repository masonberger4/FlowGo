//! Agglomerative hierarchical clustering on a distance matrix, with the
//! nearest-neighbour chain algorithm (O(n²) time and memory).

/// How the distance between two clusters is measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Linkage {
    /// Mean of all pairwise distances (R `hclust` "average", UPGMA).
    Average,
    /// Largest pairwise distance.
    Complete,
    /// Smallest pairwise distance.
    Single,
}

/// One merge: the two clusters joined and the height of the join. Clusters
/// are named by their smallest item.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Merge {
    a: usize,
    b: usize,
    height: f64,
}

/// Clusters the `n` items whose distances are in the row-major `n * n`
/// matrix `dist` and returns the merges in increasing height.
pub(crate) fn hclust(n: usize, dist: &[f64], linkage: Linkage) -> Vec<Merge> {
    let mut d = dist.to_vec();
    let mut size = vec![1usize; n];
    let mut active = vec![true; n];
    let mut merges = Vec::with_capacity(n.saturating_sub(1));
    let mut chain: Vec<usize> = Vec::with_capacity(n);
    let mut remaining = n;
    while remaining > 1 {
        if chain.is_empty() {
            if let Some(first) = active.iter().position(|&a| a) {
                chain.push(first);
            }
        }
        let Some(&top) = chain.last() else { break };
        let prev = chain.len().checked_sub(2).map(|i| chain[i]);
        // Nearest active neighbour of `top`; prefer `prev` on a tie so the
        // chain always ends at a reciprocal pair.
        let mut best = usize::MAX;
        let mut best_d = f64::INFINITY;
        if let Some(p) = prev {
            best = p;
            best_d = d[top * n + p];
        }
        for j in 0..n {
            if j == top || !active[j] {
                continue;
            }
            let dj = d[top * n + j];
            if dj < best_d {
                best_d = dj;
                best = j;
            }
        }
        if Some(best) == prev {
            chain.pop();
            chain.pop();
            let (keep, gone) = if top < best { (top, best) } else { (best, top) };
            merges.push(Merge {
                a: keep,
                b: gone,
                height: best_d,
            });
            let (sk, sg) = (size[keep] as f64, size[gone] as f64);
            for m in 0..n {
                if !active[m] || m == keep || m == gone {
                    continue;
                }
                let (dk, dg) = (d[keep * n + m], d[gone * n + m]);
                let new = match linkage {
                    Linkage::Average => (sk * dk + sg * dg) / (sk + sg),
                    Linkage::Complete => dk.max(dg),
                    Linkage::Single => dk.min(dg),
                };
                d[keep * n + m] = new;
                d[m * n + keep] = new;
            }
            active[gone] = false;
            size[keep] += size[gone];
            remaining -= 1;
        } else {
            chain.push(best);
        }
    }
    merges.sort_by(|x, y| x.height.total_cmp(&y.height));
    merges
}

/// Cuts the tree into `k` clusters and labels each item from 0, in the
/// order clusters first appear among the items (as R's `cutree` does).
pub(crate) fn cut(n: usize, merges: &[Merge], k: usize) -> Vec<u32> {
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(parent: &mut [usize], mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    let joins = n.saturating_sub(k.max(1));
    for m in merges.iter().take(joins) {
        let (ra, rb) = (find(&mut parent, m.a), find(&mut parent, m.b));
        if ra != rb {
            parent[ra.max(rb)] = ra.min(rb);
        }
    }
    let mut label = vec![u32::MAX; n];
    let mut out = vec![0u32; n];
    let mut next = 0u32;
    for (i, o) in out.iter_mut().enumerate() {
        let r = find(&mut parent, i);
        if label[r] == u32::MAX {
            label[r] = next;
            next += 1;
        }
        *o = label[r];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matrix(points: &[f64]) -> Vec<f64> {
        points
            .iter()
            .flat_map(|a| points.iter().map(move |b| (a - b).abs()))
            .collect()
    }

    #[test]
    fn average_linkage_heights() {
        // Points 0, 1, 5: join {0,1} at 1, then {0,1} with 5 at (5 + 4) / 2.
        let m = hclust(3, &matrix(&[0.0, 1.0, 5.0]), Linkage::Average);
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].height, 1.0);
        assert_eq!(m[1].height, 4.5);
    }

    #[test]
    fn complete_and_single() {
        let d = matrix(&[0.0, 1.0, 5.0]);
        assert_eq!(hclust(3, &d, Linkage::Complete)[1].height, 5.0);
        assert_eq!(hclust(3, &d, Linkage::Single)[1].height, 4.0);
    }

    #[test]
    fn cut_labels_in_order_of_appearance() {
        let pts = [10.0, 0.0, 10.5, 0.2, 20.0];
        let m = hclust(5, &matrix(&pts), Linkage::Average);
        assert_eq!(cut(5, &m, 3), vec![0, 1, 0, 1, 2]);
        assert_eq!(cut(5, &m, 1), vec![0; 5]);
        assert_eq!(cut(5, &m, 5), vec![0, 1, 2, 3, 4]);
    }
}
