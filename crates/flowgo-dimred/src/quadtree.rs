//! Barnes-Hut quadtree over the 2-D embedding, for the repulsive forces.

const NONE: u32 = u32::MAX;
/// Deep enough for any two distinct f64 positions in a box of sane size;
/// points still together at this depth stay in one leaf.
const MAX_DEPTH: u32 = 48;

#[derive(Debug, Clone, Copy)]
struct Node {
    /// Centre of mass of the points below.
    com: [f64; 2],
    count: u32,
    /// Side of this node's square.
    width: f64,
    children: [u32; 4],
    /// For a leaf, its points are `order[start..start + len]`.
    start: u32,
    len: u32,
}

impl Node {
    fn is_leaf(&self) -> bool {
        self.children == [NONE; 4]
    }
}

#[derive(Debug, Default)]
pub(crate) struct QuadTree {
    nodes: Vec<Node>,
    order: Vec<u32>,
    scratch: Vec<u32>,
}

impl QuadTree {
    /// Rebuilds the tree for `y`, reusing the buffers of the last build.
    pub(crate) fn rebuild(&mut self, y: &[[f64; 2]]) {
        self.nodes.clear();
        self.order.clear();
        self.order.extend(0..y.len() as u32);
        self.scratch.resize(y.len(), 0);
        if y.is_empty() {
            return;
        }
        let mut min = [f64::INFINITY; 2];
        let mut max = [f64::NEG_INFINITY; 2];
        for p in y {
            for a in 0..2 {
                min[a] = min[a].min(p[a]);
                max[a] = max[a].max(p[a]);
            }
        }
        let side = (max[0] - min[0]).max(max[1] - min[1]).max(1e-12) * (1.0 + 1e-9);
        self.build(y, 0, y.len(), min, side, 0);
    }

    fn build(
        &mut self,
        y: &[[f64; 2]],
        lo: usize,
        hi: usize,
        corner: [f64; 2],
        side: f64,
        depth: u32,
    ) -> u32 {
        let id = self.nodes.len() as u32;
        self.nodes.push(Node {
            com: [0.0; 2],
            count: (hi - lo) as u32,
            width: side,
            children: [NONE; 4],
            start: lo as u32,
            len: (hi - lo) as u32,
        });
        let mut com = [0.0; 2];
        if hi - lo <= 1 || depth >= MAX_DEPTH {
            for &i in &self.order[lo..hi] {
                com[0] += y[i as usize][0];
                com[1] += y[i as usize][1];
            }
        } else {
            let half = side / 2.0;
            let mid = [corner[0] + half, corner[1] + half];
            let quad = |p: [f64; 2]| usize::from(p[0] >= mid[0]) | (usize::from(p[1] >= mid[1]) << 1);
            // Counting sort of this node's points into its four quadrants.
            let mut counts = [0usize; 4];
            for &i in &self.order[lo..hi] {
                counts[quad(y[i as usize])] += 1;
            }
            let mut starts = [lo; 4];
            for q in 1..4 {
                starts[q] = starts[q - 1] + counts[q - 1];
            }
            let mut cursor = starts;
            for &i in &self.order[lo..hi] {
                let q = quad(y[i as usize]);
                self.scratch[cursor[q]] = i;
                cursor[q] += 1;
            }
            self.order[lo..hi].copy_from_slice(&self.scratch[lo..hi]);
            let mut children = [NONE; 4];
            for q in 0..4 {
                if counts[q] == 0 {
                    continue;
                }
                let c = [
                    if q & 1 == 1 { mid[0] } else { corner[0] },
                    if q & 2 == 2 { mid[1] } else { corner[1] },
                ];
                let child = self.build(y, starts[q], starts[q] + counts[q], c, half, depth + 1);
                children[q] = child;
                let node = self.nodes[child as usize];
                com[0] += node.com[0] * f64::from(node.count);
                com[1] += node.com[1] * f64::from(node.count);
            }
            self.nodes[id as usize].children = children;
        }
        let count = (hi - lo) as f64;
        self.nodes[id as usize].com = [com[0] / count, com[1] / count];
        id
    }

    /// Unnormalised repulsion on point `i`: returns (sum over j of
    /// q_ij^2 (y_i - y_j), sum over j of q_ij) with q_ij = 1 / (1 + d_ij^2),
    /// cells narrower than `theta` times their distance taken as one point.
    pub(crate) fn repulsion(
        &self,
        y: &[[f64; 2]],
        i: usize,
        theta: f64,
        stack: &mut Vec<u32>,
    ) -> ([f64; 2], f64) {
        let p = y[i];
        let theta2 = theta * theta;
        let mut force = [0.0; 2];
        let mut z = 0.0;
        stack.clear();
        if !self.nodes.is_empty() {
            stack.push(0);
        }
        while let Some(id) = stack.pop() {
            let node = &self.nodes[id as usize];
            if node.is_leaf() {
                let s = node.start as usize;
                for &j in &self.order[s..s + node.len as usize] {
                    if j as usize == i {
                        continue;
                    }
                    let dx = p[0] - y[j as usize][0];
                    let dy = p[1] - y[j as usize][1];
                    let q = 1.0 / (1.0 + dx * dx + dy * dy);
                    z += q;
                    force[0] += q * q * dx;
                    force[1] += q * q * dy;
                }
                continue;
            }
            let dx = p[0] - node.com[0];
            let dy = p[1] - node.com[1];
            let d2 = dx * dx + dy * dy;
            if node.width * node.width < theta2 * d2 {
                // A point inside the cell is never this far from its centre
                // of mass, so `i` is never counted here.
                let q = 1.0 / (1.0 + d2);
                let m = f64::from(node.count);
                z += m * q;
                force[0] += m * q * q * dx;
                force[1] += m * q * q * dy;
            } else {
                for &c in node.children.iter().rev() {
                    if c != NONE {
                        stack.push(c);
                    }
                }
            }
        }
        (force, z)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::SplitMix64;

    fn exact(y: &[[f64; 2]], i: usize) -> ([f64; 2], f64) {
        let mut f = [0.0; 2];
        let mut z = 0.0;
        for (j, q) in y.iter().enumerate() {
            if j == i {
                continue;
            }
            let dx = y[i][0] - q[0];
            let dy = y[i][1] - q[1];
            let w = 1.0 / (1.0 + dx * dx + dy * dy);
            z += w;
            f[0] += w * w * dx;
            f[1] += w * w * dy;
        }
        (f, z)
    }

    #[test]
    fn theta_zero_is_exact_and_half_is_close() {
        let mut rng = SplitMix64::new(2);
        let mut y: Vec<[f64; 2]> = (0..500)
            .map(|_| [rng.gaussian() * 10.0, rng.gaussian() * 10.0])
            .collect();
        // Duplicates must not break the tree.
        y.extend_from_within(0..20);
        let mut tree = QuadTree::default();
        tree.rebuild(&y);
        let mut stack = Vec::new();
        let (mut err, mut total, mut z_err, mut z_total) = (0.0, 0.0, 0.0, 0.0);
        for i in 0..y.len() {
            let (ef, ez) = exact(&y, i);
            let (f, z) = tree.repulsion(&y, i, 0.0, &mut stack);
            assert!((z - ez).abs() < 1e-9 * ez.max(1.0));
            assert!((f[0] - ef[0]).abs() < 1e-9 && (f[1] - ef[1]).abs() < 1e-9);
            let (f, z) = tree.repulsion(&y, i, 0.5, &mut stack);
            z_err += (z - ez).abs();
            z_total += ez;
            // Single forces can nearly cancel, so judge the error overall.
            err += (f[0] - ef[0]).hypot(f[1] - ef[1]);
            total += ef[0].hypot(ef[1]);
        }
        assert!(z_err < 0.01 * z_total, "relative Z error {}", z_err / z_total);
        assert!(err < 0.03 * total, "relative force error {}", err / total);
    }
}
