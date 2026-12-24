//! Least-squares fitting: Levenberg-Marquardt with a numerical Jacobian, and
//! the normal distribution function it needs. Small and dependency free: a
//! platform fits at most a dozen parameters to a few hundred bins.

/// One number a fit found by trying: where it started, where it ended, and
/// what the sum the fit makes small becomes when the number alone is moved.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Searched {
    /// Where the search started.
    pub start: f64,
    /// What it found.
    pub value: f64,
    /// The sum with this number 1% lower. `None` when the model has no such
    /// curve.
    pub lower: Option<f64>,
    /// The sum with this number 1% higher.
    pub higher: Option<f64>,
}

impl Searched {
    /// Moves `value` by 1% each way and asks `sum` what that gives.
    pub(crate) fn new(start: f64, value: f64, sum: impl Fn(f64) -> Option<f64>) -> Self {
        Self {
            start,
            value,
            lower: sum(value * 0.99),
            higher: sum(value * 1.01),
        }
    }
}

/// How far a bin's count is from the model, as the fits weigh it: divided by
/// the square root of the count, or by 1 for an empty bin.
pub(crate) fn weighted(count: f64, model: f64) -> f64 {
    (count - model) / count.max(1.0).sqrt()
}

/// The normal cumulative distribution at `z` standard deviations.
pub(crate) fn normal_cdf(z: f64) -> f64 {
    0.5 * erfc(-z / std::f64::consts::SQRT_2)
}

/// The complementary error function, to a relative error below 1.2e-7
/// everywhere (Numerical Recipes' Chebyshev fit, `erfcc`).
fn erfc(x: f64) -> f64 {
    let z = x.abs();
    let t = 1.0 / (1.0 + 0.5 * z);
    let poly = -z * z - 1.265_512_23
        + t * (1.000_023_68
            + t * (0.374_091_96
                + t * (0.096_784_18
                    + t * (-0.186_288_06
                        + t * (0.278_868_07
                            + t * (-1.135_203_98
                                + t * (1.488_515_87 + t * (-0.822_152_23 + t * 0.170_872_77))))))));
    let r = t * poly.exp();
    if x >= 0.0 { r } else { 2.0 - r }
}

/// The share of a normal distribution with mean `mu` and standard deviation
/// `sigma` that falls in `[a, b)`.
pub(crate) fn normal_mass(a: f64, b: f64, mu: f64, sigma: f64) -> f64 {
    if sigma <= 0.0 || !sigma.is_finite() {
        return if mu >= a && mu < b { 1.0 } else { 0.0 };
    }
    (normal_cdf((b - mu) / sigma) - normal_cdf((a - mu) / sigma)).max(0.0)
}

/// Minimizes the sum of squared residuals over `params` in place and
/// returns that sum. `residuals` writes one residual per data point and
/// returns `false` when the parameters are outside its domain.
pub(crate) fn levenberg_marquardt(
    params: &mut [f64],
    mut residuals: impl FnMut(&[f64], &mut Vec<f64>) -> bool,
    max_iterations: usize,
) -> Option<f64> {
    let n = params.len();
    let mut r = Vec::new();
    if !residuals(params, &mut r) || r.is_empty() {
        return None;
    }
    let m = r.len();
    let mut cost = sum_sq(&r);
    if !cost.is_finite() {
        return None;
    }
    let mut lambda = 1e-3;
    let mut jac = vec![0.0; m * n];
    let mut trial = params.to_vec();
    let mut r_trial = Vec::with_capacity(m);

    for _ in 0..max_iterations {
        // Forward differences, column by column.
        for j in 0..n {
            let h = 1e-6 * params[j].abs().max(1e-3);
            trial.copy_from_slice(params);
            trial[j] += h;
            if !residuals(&trial, &mut r_trial) || r_trial.len() != m {
                return Some(cost);
            }
            for i in 0..m {
                jac[i * n + j] = (r_trial[i] - r[i]) / h;
            }
        }
        // J^T J and J^T r.
        let mut jtj = vec![0.0; n * n];
        let mut jtr = vec![0.0; n];
        for i in 0..m {
            let row = &jac[i * n..(i + 1) * n];
            for a in 0..n {
                jtr[a] += row[a] * r[i];
                for b in a..n {
                    jtj[a * n + b] += row[a] * row[b];
                }
            }
        }
        for a in 0..n {
            for b in 0..a {
                jtj[a * n + b] = jtj[b * n + a];
            }
        }

        let mut improved = false;
        while lambda < 1e12 {
            let mut lhs = jtj.clone();
            for a in 0..n {
                lhs[a * n + a] += lambda * jtj[a * n + a].max(1e-12);
            }
            let mut step: Vec<f64> = jtr.iter().map(|g| -g).collect();
            if !solve(&mut lhs, &mut step, n) {
                lambda *= 10.0;
                continue;
            }
            for j in 0..n {
                trial[j] = params[j] + step[j];
            }
            if residuals(&trial, &mut r_trial) && r_trial.len() == m {
                let c = sum_sq(&r_trial);
                if c.is_finite() && c < cost {
                    let gain = (cost - c) / cost.max(f64::MIN_POSITIVE);
                    params.copy_from_slice(&trial);
                    std::mem::swap(&mut r, &mut r_trial);
                    cost = c;
                    lambda = (lambda / 10.0).max(1e-12);
                    improved = true;
                    if gain < 1e-10 {
                        return Some(cost);
                    }
                    break;
                }
            }
            lambda *= 10.0;
        }
        if !improved {
            break;
        }
    }
    Some(cost)
}

fn sum_sq(r: &[f64]) -> f64 {
    r.iter().map(|x| x * x).sum()
}

/// Solves `a x = b` in place (Gaussian elimination with partial pivoting).
pub(crate) fn solve(a: &mut [f64], b: &mut [f64], n: usize) -> bool {
    for col in 0..n {
        let pivot = (col..n)
            .max_by(|&x, &y| a[x * n + col].abs().total_cmp(&a[y * n + col].abs()))
            .unwrap_or(col);
        if a[pivot * n + col].abs() < 1e-300 {
            return false;
        }
        if pivot != col {
            for k in 0..n {
                a.swap(pivot * n + k, col * n + k);
            }
            b.swap(pivot, col);
        }
        for row in col + 1..n {
            let f = a[row * n + col] / a[col * n + col];
            for k in col..n {
                a[row * n + k] -= f * a[col * n + k];
            }
            b[row] -= f * b[col];
        }
    }
    for row in (0..n).rev() {
        let mut s = b[row];
        for k in row + 1..n {
            s -= a[row * n + k] * b[k];
        }
        b[row] = s / a[row * n + row];
    }
    b.iter().all(|x| x.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cdf_matches_known_values() {
        assert!((normal_cdf(0.0) - 0.5).abs() < 1e-7);
        assert!((normal_cdf(1.0) - 0.841_344_746).abs() < 1e-7);
        assert!((normal_cdf(-1.959_963_985) - 0.025).abs() < 1e-7);
    }

    #[test]
    fn fits_a_line() {
        let xs = [0.0, 1.0, 2.0, 3.0];
        let mut p = [0.0, 0.0];
        let cost = levenberg_marquardt(
            &mut p,
            |p, r| {
                r.clear();
                r.extend(xs.iter().map(|x| p[0] + p[1] * x - (1.0 + 2.0 * x)));
                true
            },
            100,
        );
        assert!(cost.is_some_and(|c| c < 1e-12));
        assert!((p[0] - 1.0).abs() < 1e-6 && (p[1] - 2.0).abs() < 1e-6);
    }
}
