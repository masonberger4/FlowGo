//! Input similarities: per-event Gaussian kernels calibrated to the
//! perplexity, made symmetric and stored sparse.

use crate::knn::Neighbors;

/// The joint probabilities P, symmetric, summing to 1, in compressed rows.
#[derive(Debug)]
pub(crate) struct Sparse {
    pub(crate) row_ptr: Vec<usize>,
    pub(crate) col: Vec<u32>,
    pub(crate) val: Vec<f32>,
}

impl Sparse {
    pub(crate) fn row(&self, i: usize) -> (&[u32], &[f32]) {
        let r = self.row_ptr[i]..self.row_ptr[i + 1];
        (&self.col[r.clone()], &self.val[r])
    }

    /// Sum of P log P, the constant part of the KL divergence.
    pub(crate) fn entropy_term(&self) -> f64 {
        self.val
            .iter()
            .filter(|&&p| p > 0.0)
            .map(|&p| {
                let p = f64::from(p);
                p * p.ln()
            })
            .sum()
    }
}

/// Finds, for one event, the kernel precision whose distribution over the
/// neighbours has the wanted entropy, and writes that distribution to `out`.
/// `dist2` is nearest first.
pub(crate) fn calibrate_row(dist2: &[f64], perplexity: f64, out: &mut [f64]) {
    let target = perplexity.ln();
    let d_min = dist2.first().copied().unwrap_or(0.0);
    let mut beta = 1.0;
    let mut lo = f64::NEG_INFINITY;
    let mut hi = f64::INFINITY;
    for _ in 0..200 {
        let mut sum = 0.0;
        let mut weighted = 0.0;
        for (p, &d) in out.iter_mut().zip(dist2) {
            // Shift by the nearest distance so the largest weight is 1 and
            // nothing underflows to an all-zero row.
            let shifted = d - d_min;
            *p = (-beta * shifted).exp();
            sum += *p;
            weighted += *p * shifted;
        }
        let entropy = sum.ln() + beta * weighted / sum;
        let diff = entropy - target;
        if diff.abs() < 1e-5 {
            break;
        }
        if diff > 0.0 {
            lo = beta;
            beta = if hi.is_finite() {
                (beta + hi) / 2.0
            } else {
                beta * 2.0
            };
        } else {
            hi = beta;
            beta = if lo.is_finite() {
                (beta + lo) / 2.0
            } else {
                beta / 2.0
            };
        }
    }
    let sum: f64 = out.iter().sum();
    for p in out.iter_mut() {
        *p /= sum;
    }
}

/// Builds P from the neighbour lists: p(j|i) per row, then
/// P_ij = (p(j|i) + p(i|j)) / 2n.
pub(crate) fn joint_probabilities(nb: &Neighbors, perplexity: f64, threads: usize) -> Sparse {
    let k = nb.k;
    let n = nb.idx.len() / k.max(1);
    let mut cond = vec![0.0f64; n * k];
    let per = n.div_ceil(threads.max(1)).max(1);
    std::thread::scope(|scope| {
        for (rows_out, rows_d) in cond.chunks_mut(per * k).zip(nb.dist2.chunks(per * k)) {
            scope.spawn(move || {
                for (out, d) in rows_out.chunks_mut(k).zip(rows_d.chunks(k)) {
                    calibrate_row(d, perplexity, out);
                }
            });
        }
    });

    // Each listed pair (i, j) lands in row i and row j.
    let mut counts = vec![k; n];
    for &j in &nb.idx {
        counts[j as usize] += 1;
    }
    let mut row_ptr = Vec::with_capacity(n + 1);
    row_ptr.push(0usize);
    for c in &counts {
        let last = row_ptr.last().copied().unwrap_or(0);
        row_ptr.push(last + c);
    }
    let total = row_ptr[n];
    let mut entries: Vec<(u32, f32)> = vec![(0, 0.0); total];
    let mut cursor: Vec<usize> = row_ptr[..n].to_vec();
    for i in 0..n {
        for (&j, &p) in nb.idx[i * k..(i + 1) * k].iter().zip(&cond[i * k..(i + 1) * k]) {
            let p = p as f32;
            entries[cursor[i]] = (j, p);
            cursor[i] += 1;
            entries[cursor[j as usize]] = (i as u32, p);
            cursor[j as usize] += 1;
        }
    }
    drop(cond);

    // Merge each row's duplicate columns and compact in place.
    let scale = 1.0 / (2.0 * n as f64);
    let mut col = Vec::with_capacity(total);
    let mut val = Vec::with_capacity(total);
    let mut new_ptr = Vec::with_capacity(n + 1);
    new_ptr.push(0usize);
    for i in 0..n {
        let row = &mut entries[row_ptr[i]..row_ptr[i + 1]];
        row.sort_unstable_by_key(|e| e.0);
        let mut r = 0;
        while r < row.len() {
            let c = row[r].0;
            let mut sum = f64::from(row[r].1);
            r += 1;
            while r < row.len() && row[r].0 == c {
                sum += f64::from(row[r].1);
                r += 1;
            }
            col.push(c);
            val.push((sum * scale) as f32);
        }
        new_ptr.push(col.len());
    }
    col.shrink_to_fit();
    val.shrink_to_fit();
    Sparse {
        row_ptr: new_ptr,
        col,
        val,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knn::{Points, exact_knn};
    use crate::rng::SplitMix64;

    #[test]
    fn row_entropy_matches_perplexity() {
        let mut rng = SplitMix64::new(5);
        let mut d: Vec<f64> = (0..90).map(|_| rng.next_f64() * 50.0).collect();
        d.sort_by(f64::total_cmp);
        let mut p = vec![0.0; 90];
        calibrate_row(&d, 30.0, &mut p);
        let h: f64 = -p.iter().filter(|&&x| x > 0.0).map(|x| x * x.ln()).sum::<f64>();
        assert!((h.exp() - 30.0).abs() < 1e-3, "perplexity {}", h.exp());
        assert!((p.iter().sum::<f64>() - 1.0).abs() < 1e-12);
    }

    #[test]
    fn equal_distances_give_uniform_row() {
        let d = vec![0.0; 10];
        let mut p = vec![0.0; 10];
        calibrate_row(&d, 3.0, &mut p);
        assert!(p.iter().all(|&x| (x - 0.1).abs() < 1e-12));
    }

    #[test]
    fn joint_is_symmetric_and_sums_to_one() {
        let mut rng = SplitMix64::new(9);
        let values: Vec<f32> = (0..400 * 4).map(|_| rng.gaussian() as f32).collect();
        let points = Points {
            values: &values,
            dims: 4,
        };
        let nb = exact_knn(points, 15, 1, 2);
        let p = joint_probabilities(&nb, 5.0, 2);
        let sum: f64 = p.val.iter().map(|&v| f64::from(v)).sum();
        assert!((sum - 1.0).abs() < 1e-5, "sum {sum}");
        for i in 0..400 {
            let (cols, vals) = p.row(i);
            assert!(cols.windows(2).all(|w| w[0] < w[1]));
            for (&j, &v) in cols.iter().zip(vals) {
                let (cj, vj) = p.row(j as usize);
                let pos = cj.binary_search(&(i as u32));
                assert_eq!(pos.map(|x| vj[x]), Ok(v));
            }
        }
    }
}
