//! Gates as bitmaps on the integer grid.
//!
//! Once events and gate coordinates are integers, a gate is a set of grid
//! cells. Each gate is drawn once into a bitmap of `N x N` cells (8 KB at the
//! default resolution), and an event then costs one bit lookup.

use crate::scale::NO_BIN;

/// FlowJo's membership test for an integer point and an integer polygon.
///
/// A point strictly inside the polygon, by the even-odd rule, is in. A
/// point strictly outside is out. A point exactly on an edge is in when
/// FlowJo's own on-edge test says so. That test is done in double
/// precision, anchored on the edge's second vertex `B`, in exactly this
/// order of operations:
///
/// ```text
/// B.y + (px - B.x) / (A.x - B.x) * (A.y - B.y) == py     (px == A.x on a vertical edge)
/// ```
///
/// For nearly every lattice point of an edge the left side is exact and
/// the point is in. For a few it is one rounding step away, and FlowJo
/// leaves the event out: on the edge from (93, 38) to (135, 206), the
/// points (108, 98) and (112, 114) are out and the other 41 are in. Both
/// halves of the rule were recovered from counts FlowJo stored.
///
/// The polygon is closed from its last vertex back to its first. `vx` and
/// `vy` hold the vertex coordinates in stored order; if their lengths
/// differ, the extra values are ignored.
pub fn in_flowjo_polygon(px: i64, py: i64, vx: &[i64], vy: &[i64]) -> bool {
    let n = vx.len().min(vy.len());
    let mut inside = false;
    let mut on_edge = false;
    let mut kept = false;
    for i in 0..n {
        let j = if i + 1 == n { 0 } else { i + 1 };
        let (ax, ay, bx, by) = (vx[i], vy[i], vx[j], vy[j]);
        // Exact, whatever the size of the vertices.
        let cross = i128::from(bx - ax) * i128::from(py - ay) - i128::from(by - ay) * i128::from(px - ax);
        let boxed = ax.min(bx) <= px && px <= ax.max(bx) && ay.min(by) <= py && py <= ay.max(by);
        if boxed {
            on_edge |= cross == 0;
            kept |= if ax == bx {
                px == ax
            } else {
                let (ax, ay, bx, by) = (ax as f64, ay as f64, bx as f64, by as f64);
                by + (px as f64 - bx) / (ax - bx) * (ay - by) == py as f64
            };
        }
        // Does the edge cross the horizontal line through the point, to the
        // right of the point?
        if (ay > py) != (by > py) && (cross > 0) == (by > ay) {
            inside = !inside;
        }
    }
    (inside && !on_edge) || kept
}

/// An inclusive run of bins on one axis. Empty when `lo` is above `hi`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BinRange {
    pub(crate) lo: i64,
    pub(crate) hi: i64,
}

impl BinRange {
    /// The part of the range that is on an axis of `n` bins, if any.
    pub(crate) fn on_grid(self, n: usize) -> Option<(usize, usize)> {
        let lo = self.lo.max(0);
        let hi = self.hi.min(n as i64 - 1);
        (lo <= hi).then_some((lo as usize, hi as usize))
    }
}

/// The cells of an `n x n` grid that are inside a gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GridMask {
    n: usize,
    bits: Vec<u64>,
}

impl GridMask {
    fn empty(n: usize) -> GridMask {
        GridMask {
            n,
            bits: vec![0; (n * n).div_ceil(64)],
        }
    }

    fn set(&mut self, x: usize, y: usize) {
        let cell = y * self.n + x;
        self.bits[cell / 64] |= 1 << (cell % 64);
    }

    /// Whether the cell is inside. A bin off the grid, such as the bin of a
    /// NaN value, is not.
    #[inline]
    pub(crate) fn contains(&self, x: u16, y: u16) -> bool {
        debug_assert!(NO_BIN as usize >= self.n);
        let (x, y) = (usize::from(x), usize::from(y));
        if x >= self.n || y >= self.n {
            return false;
        }
        let cell = y * self.n + x;
        self.bits[cell / 64] >> (cell % 64) & 1 == 1
    }

    /// Cells inside the gate.
    pub(crate) fn cells(&self) -> usize {
        self.bits.iter().map(|w| w.count_ones() as usize).sum()
    }

    /// The cells FlowJo counts as inside the integer polygon with these
    /// vertices.
    pub(crate) fn polygon(n: usize, vx: &[i64], vy: &[i64]) -> GridMask {
        let mut mask = GridMask::empty(n);
        let bounds = |v: &[i64]| {
            let lo = v.iter().copied().min()?;
            let hi = v.iter().copied().max()?;
            BinRange { lo, hi }.on_grid(n)
        };
        if let (Some((x0, x1)), Some((y0, y1))) = (bounds(vx), bounds(vy)) {
            for y in y0..=y1 {
                for x in x0..=x1 {
                    if in_flowjo_polygon(x as i64, y as i64, vx, vy) {
                        mask.set(x, y);
                    }
                }
            }
        }
        mask
    }

    /// Every cell whose bins are inside both ranges.
    pub(crate) fn rectangle(n: usize, x: BinRange, y: BinRange) -> GridMask {
        let mut mask = GridMask::empty(n);
        if let (Some((x0, x1)), Some((y0, y1))) = (x.on_grid(n), y.on_grid(n)) {
            for cy in y0..=y1 {
                for cx in x0..=x1 {
                    mask.set(cx, cy);
                }
            }
        }
        mask
    }

    /// Every cell whose distances to the two foci add up to no more than
    /// `distance`. All three are in grid units.
    pub(crate) fn ellipse(n: usize, foci: [[f64; 2]; 2], distance: f64) -> GridMask {
        let mut mask = GridMask::empty(n);
        let reach = distance / 2.0;
        let bounds = |axis: usize| {
            let centre = (foci[0][axis] + foci[1][axis]) / 2.0;
            let lo = (centre - reach).floor().clamp(-1.0, n as f64);
            let hi = (centre + reach).ceil().clamp(-1.0, n as f64);
            BinRange {
                lo: lo as i64,
                hi: hi as i64,
            }
            .on_grid(n)
        };
        if let (Some((x0, x1)), Some((y0, y1))) = (bounds(0), bounds(1)) {
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let (fx, fy) = (x as f64, y as f64);
                    let sum =
                        (fx - foci[0][0]).hypot(fy - foci[0][1]) + (fx - foci[1][0]).hypot(fy - foci[1][1]);
                    if sum <= distance {
                        mask.set(x, y);
                    }
                }
            }
        }
        mask
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn square_includes_its_boundary() {
        let (vx, vy) = ([2, 6, 6, 2], [2, 2, 6, 6]);
        assert!(in_flowjo_polygon(4, 4, &vx, &vy));
        for (x, y) in [(2, 2), (6, 6), (2, 4), (4, 6), (6, 3)] {
            assert!(in_flowjo_polygon(x, y, &vx, &vy), "({x}, {y}) is on the boundary");
        }
        for (x, y) in [(1, 4), (7, 4), (4, 1), (4, 7), (7, 7)] {
            assert!(!in_flowjo_polygon(x, y, &vx, &vy), "({x}, {y}) is outside");
        }
    }

    #[test]
    fn a_few_edge_points_fail_the_floating_point_test() {
        // The edge from (93, 38) to (135, 206) passes through (93 + k, 38 + 4k).
        let (vx, vy) = ([93, 135, 20, 20], [38, 206, 206, 38]);
        for k in 0..=42 {
            let (x, y) = (93 + k, 38 + 4 * k);
            let expected = k != 15 && k != 19;
            assert_eq!(in_flowjo_polygon(x, y, &vx, &vy), expected, "k = {k}");
            // One step left is inside, one step right is outside.
            assert!(in_flowjo_polygon(x - 1, y, &vx, &vy));
            assert!(!in_flowjo_polygon(x + 1, y, &vx, &vy));
        }
    }

    #[test]
    fn degenerate_polygons() {
        assert!(!in_flowjo_polygon(0, 0, &[], &[]));
        assert!(in_flowjo_polygon(3, 3, &[3], &[3]));
        assert!(!in_flowjo_polygon(3, 4, &[3], &[3]));
        // A segment contains exactly its lattice points.
        assert!(in_flowjo_polygon(2, 2, &[0, 4], &[0, 4]));
        assert!(!in_flowjo_polygon(2, 3, &[0, 4], &[0, 4]));
    }

    #[test]
    fn huge_vertices_do_not_overflow() {
        let far = 1_000_000_000_000;
        let (vx, vy) = ([-far, far, far, -far], [-far, -far, far, far]);
        assert!(in_flowjo_polygon(5, 5, &vx, &vy));
        assert!(in_flowjo_polygon(far, 0, &vx, &vy));
        assert!(!in_flowjo_polygon(far + 1, 0, &vx, &vy));
    }

    #[test]
    fn polygon_raster_agrees_with_the_point_test() {
        let (vx, vy) = ([-3, 9, 14, 4, 20], [1, -2, 8, 10, 30]);
        let mask = GridMask::polygon(16, &vx, &vy);
        for y in 0..16_u16 {
            for x in 0..16_u16 {
                assert_eq!(
                    mask.contains(x, y),
                    in_flowjo_polygon(i64::from(x), i64::from(y), &vx, &vy)
                );
            }
        }
        assert!(!mask.contains(16, 0));
        assert!(!mask.contains(NO_BIN, 3));
    }

    #[test]
    fn rectangle_is_the_same_as_its_four_corner_polygon() {
        let rect = GridMask::rectangle(32, BinRange { lo: 3, hi: 17 }, BinRange { lo: -4, hi: 9 });
        let poly = GridMask::polygon(32, &[3, 17, 17, 3], &[-4, -4, 9, 9]);
        assert_eq!(rect, poly);
        assert_eq!(rect.cells(), 15 * 10);
        let empty = GridMask::rectangle(32, BinRange { lo: 9, hi: 3 }, BinRange { lo: 0, hi: 31 });
        assert_eq!(empty.cells(), 0);
        let off = GridMask::rectangle(32, BinRange { lo: 40, hi: 50 }, BinRange { lo: 0, hi: 31 });
        assert_eq!(off.cells(), 0);
    }

    #[test]
    fn circle_and_ellipse() {
        // Both foci in one place make a circle of radius distance / 2.
        let circle = GridMask::ellipse(64, [[30.0, 30.0], [30.0, 30.0]], 10.0);
        assert!(circle.contains(30, 30) && circle.contains(35, 30) && circle.contains(30, 25));
        assert!(circle.contains(33, 34) && !circle.contains(34, 34) && !circle.contains(36, 30));
        assert_eq!(circle.cells(), 81);
        // Long axis along x: reaches 10 either side of the centre, 6 above and below.
        let ellipse = GridMask::ellipse(64, [[22.0, 30.0], [38.0, 30.0]], 20.0);
        assert!(ellipse.contains(20, 30) && ellipse.contains(40, 30) && !ellipse.contains(41, 30));
        assert!(ellipse.contains(30, 36) && !ellipse.contains(30, 37));
        // Too short to reach from one focus to the other: nothing is inside.
        assert_eq!(
            GridMask::ellipse(64, [[22.0, 30.0], [38.0, 30.0]], 15.0).cells(),
            0
        );
        // Partly off the grid.
        let corner = GridMask::ellipse(64, [[0.0, 0.0], [0.0, 0.0]], 4.0);
        assert_eq!(corner.cells(), 6);
    }
}
