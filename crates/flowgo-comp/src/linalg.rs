//! The two solvers compensation and unmixing need, on small dense matrices
//! stored row by row. A matrix here has at most a few hundred rows, so
//! clarity wins over speed.

/// A pivot or diagonal entry smaller than this, relative to the largest one,
/// marks the matrix as one that cannot be solved.
const RANK_TOLERANCE: f64 = 1e-12;

/// The inverse of the `n` by `n` matrix `a`, by Gauss-Jordan elimination with
/// partial pivoting. `None` when the matrix has no inverse.
pub(crate) fn invert(n: usize, a: &[f64]) -> Option<Vec<f64>> {
    if n == 0 || a.len() != n * n {
        return None;
    }
    let largest = a.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    if largest == 0.0 || !largest.is_finite() {
        return None;
    }
    let mut work = a.to_vec();
    let mut inverse = vec![0.0; n * n];
    for i in 0..n {
        inverse[i * n + i] = 1.0;
    }
    for col in 0..n {
        let pivot_row =
            (col..n).max_by(|&x, &y| work[x * n + col].abs().total_cmp(&work[y * n + col].abs()))?;
        let pivot = work[pivot_row * n + col];
        if pivot.abs() <= largest * RANK_TOLERANCE {
            return None;
        }
        if pivot_row != col {
            for k in 0..n {
                work.swap(pivot_row * n + k, col * n + k);
                inverse.swap(pivot_row * n + k, col * n + k);
            }
        }
        for k in 0..n {
            work[col * n + k] /= pivot;
            inverse[col * n + k] /= pivot;
        }
        for row in 0..n {
            let factor = work[row * n + col];
            if row == col || factor == 0.0 {
                continue;
            }
            for k in 0..n {
                work[row * n + k] -= factor * work[col * n + k];
                inverse[row * n + k] -= factor * inverse[col * n + k];
            }
        }
    }
    inverse.iter().all(|v| v.is_finite()).then_some(inverse)
}

/// The pseudo-inverse of the `m` by `n` matrix `a` (`m >= n`, columns
/// independent), by Householder QR. The result is `n` by `m`, and multiplying
/// it with a vector `y` gives the `x` that makes `a x` closest to `y` in the
/// least-squares sense. `None` when the columns are not independent.
pub(crate) fn pseudo_inverse(m: usize, n: usize, a: &[f64]) -> Option<Vec<f64>> {
    if n == 0 || m < n || a.len() != m * n || a.iter().any(|v| !v.is_finite()) {
        return None;
    }
    // After the loop `r` holds R in its upper triangle and `qt` holds Q
    // transposed, so that qt * a = r.
    let mut r = a.to_vec();
    let mut qt = vec![0.0; m * m];
    for i in 0..m {
        qt[i * m + i] = 1.0;
    }
    let mut v = vec![0.0; m];
    for k in 0..n {
        let norm = (k..m).map(|i| r[i * n + k] * r[i * n + k]).sum::<f64>().sqrt();
        if norm == 0.0 {
            return None;
        }
        // Reflect column k onto the axis, away from its own sign so that no
        // digits cancel.
        let alpha = if r[k * n + k] > 0.0 { -norm } else { norm };
        for i in k..m {
            v[i] = r[i * n + k];
        }
        v[k] -= alpha;
        let vtv = (k..m).map(|i| v[i] * v[i]).sum::<f64>();
        if vtv == 0.0 {
            return None;
        }
        for j in k..n {
            let dot = (k..m).map(|i| v[i] * r[i * n + j]).sum::<f64>();
            let factor = 2.0 * dot / vtv;
            for i in k..m {
                r[i * n + j] -= factor * v[i];
            }
        }
        for j in 0..m {
            let dot = (k..m).map(|i| v[i] * qt[i * m + j]).sum::<f64>();
            let factor = 2.0 * dot / vtv;
            for i in k..m {
                qt[i * m + j] -= factor * v[i];
            }
        }
    }
    let largest = (0..n).fold(0.0f64, |d, k| d.max(r[k * n + k].abs()));
    if (0..n).any(|k| r[k * n + k].abs() <= largest * RANK_TOLERANCE) {
        return None;
    }
    // Solve R x = (first n rows of qt), one column of the result at a time.
    let mut out = vec![0.0; n * m];
    for j in 0..m {
        for i in (0..n).rev() {
            let mut sum = qt[i * m + j];
            for l in i + 1..n {
                sum -= r[i * n + l] * out[l * m + j];
            }
            out[i * m + j] = sum / r[i * n + i];
        }
    }
    out.iter().all(|v| v.is_finite()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn multiply(rows: usize, inner: usize, cols: usize, a: &[f64], b: &[f64]) -> Vec<f64> {
        let mut out = vec![0.0; rows * cols];
        for i in 0..rows {
            for j in 0..cols {
                out[i * cols + j] = (0..inner).map(|k| a[i * inner + k] * b[k * cols + j]).sum();
            }
        }
        out
    }

    fn assert_identity(n: usize, m: &[f64]) {
        for i in 0..n {
            for j in 0..n {
                let want = if i == j { 1.0 } else { 0.0 };
                assert!(
                    (m[i * n + j] - want).abs() < 1e-12,
                    "entry {i},{j} is {}",
                    m[i * n + j]
                );
            }
        }
    }

    #[test]
    fn inverse_times_matrix_is_identity() {
        let a = [1.0, 0.2, 0.05, 0.1, 1.0, 0.3, 0.0, 0.15, 1.0];
        let inverse = invert(3, &a).unwrap();
        assert_identity(3, &multiply(3, 3, 3, &a, &inverse));
        assert_identity(3, &multiply(3, 3, 3, &inverse, &a));
    }

    #[test]
    fn inverse_of_identity_is_exact() {
        let a = [1.0, 0.0, 0.0, 1.0];
        assert_eq!(invert(2, &a).unwrap(), a);
    }

    #[test]
    fn inverse_needs_a_pivot_swap() {
        let a = [0.0, 1.0, 1.0, 0.0];
        assert_eq!(invert(2, &a).unwrap(), a);
    }

    #[test]
    fn singular_matrices_are_refused() {
        assert!(invert(2, &[1.0, 2.0, 2.0, 4.0]).is_none());
        assert!(invert(2, &[0.0; 4]).is_none());
        assert!(invert(2, &[1.0, f64::NAN, 0.0, 1.0]).is_none());
        assert!(pseudo_inverse(3, 2, &[1.0, 2.0, 2.0, 4.0, 3.0, 6.0]).is_none());
        assert!(pseudo_inverse(2, 3, &[0.0; 6]).is_none());
    }

    #[test]
    fn pseudo_inverse_is_a_left_inverse() {
        // 4 detectors, 2 spectra.
        let a = [1.0, 0.1, 0.5, 0.3, 0.2, 1.0, 0.05, 0.6];
        let pinv = pseudo_inverse(4, 2, &a).unwrap();
        assert_identity(2, &multiply(2, 4, 2, &pinv, &a));
    }

    #[test]
    fn pseudo_inverse_gives_the_least_squares_fit() {
        // Fit a line through (0,1), (1,3), (2,4): slope 1.5, offset 7/6.
        let a = [0.0, 1.0, 1.0, 1.0, 2.0, 1.0];
        let pinv = pseudo_inverse(3, 2, &a).unwrap();
        let x = multiply(2, 3, 1, &pinv, &[1.0, 3.0, 4.0]);
        assert!((x[0] - 1.5).abs() < 1e-12);
        assert!((x[1] - 7.0 / 6.0).abs() < 1e-12);
    }

    #[test]
    fn pseudo_inverse_of_a_square_matrix_is_its_inverse() {
        let a = [1.0, 0.2, 0.05, 0.1, 1.0, 0.3, 0.0, 0.15, 1.0];
        let inverse = invert(3, &a).unwrap();
        let pinv = pseudo_inverse(3, 3, &a).unwrap();
        for (x, y) in inverse.iter().zip(&pinv) {
            assert!((x - y).abs() < 1e-12);
        }
    }
}
