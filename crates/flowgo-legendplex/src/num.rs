//! Small numeric helpers: least squares, order statistics, the F distribution.

/// Minimizes the sum of squared residuals over `params` in place (Levenberg-Marquardt with
/// forward-difference Jacobians) and returns that sum. `residuals` writes one residual per
/// point and returns `false` when the parameters are outside its domain.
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
                    if gain < 1e-12 {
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

pub(crate) fn sum_sq(r: &[f64]) -> f64 {
    r.iter().map(|x| x * x).sum()
}

/// Solves `a x = b` in place (Gaussian elimination with partial pivoting).
fn solve(a: &mut [f64], b: &mut [f64], n: usize) -> bool {
    for col in 0..n {
        let pivot = (col..n)
            .max_by(|&i, &j| a[i * n + col].abs().total_cmp(&a[j * n + col].abs()))
            .unwrap_or(col);
        if a[pivot * n + col].abs() < 1e-300 {
            return false;
        }
        if pivot != col {
            for k in 0..n {
                a.swap(col * n + k, pivot * n + k);
            }
            b.swap(col, pivot);
        }
        for row in col + 1..n {
            let f = a[row * n + col] / a[col * n + col];
            for k in col..n {
                a[row * n + k] -= f * a[col * n + k];
            }
            b[row] -= f * b[col];
        }
    }
    for col in (0..n).rev() {
        let mut s = b[col];
        for k in col + 1..n {
            s -= a[col * n + k] * b[k];
        }
        b[col] = s / a[col * n + col];
    }
    b.iter().all(|v| v.is_finite())
}

/// Median of finite values; `None` when there are none.
pub(crate) fn median(values: &[f64]) -> Option<f64> {
    middle(values).map(|m| m.median)
}

/// The middle of a set of values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Middle {
    /// The finite values, the only ones that count.
    pub values: usize,
    /// The middle value, or the lower one of the two in the middle.
    pub low: f64,
    /// The middle value, or the upper one of the two in the middle.
    pub high: f64,
    /// The median: halfway between them.
    pub median: f64,
}

/// The median of the finite values, with the values it lies between.
pub fn middle(values: &[f64]) -> Option<Middle> {
    let mut v: Vec<f64> = values.iter().copied().filter(|x| x.is_finite()).collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    let n = v.len();
    let (low, high) = (v[(n - 1) / 2], v[n / 2]);
    Some(Middle {
        values: n,
        low,
        high,
        median: if n % 2 == 1 { low } else { (low + high) / 2.0 },
    })
}

/// Median absolute deviation scaled to a normal sd (× 1.4826).
pub(crate) fn mad_sd(values: &[f64], center: f64) -> f64 {
    let dev: Vec<f64> = values.iter().map(|x| (x - center).abs()).collect();
    median(&dev).unwrap_or(0.0) * 1.4826
}

pub(crate) fn mean_sd(values: &[f64]) -> (f64, f64) {
    let n = values.len() as f64;
    if values.is_empty() {
        return (f64::NAN, f64::NAN);
    }
    let mean = values.iter().sum::<f64>() / n;
    if values.len() < 2 {
        return (mean, f64::NAN);
    }
    let var = values.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1.0);
    (mean, var.sqrt())
}

/// Natural log of the gamma function (Lanczos, g = 7).
fn ln_gamma(x: f64) -> f64 {
    const C: [f64; 9] = [
        0.999_999_999_999_809_9,
        676.520_368_121_885_1,
        -1_259.139_216_722_402_8,
        771.323_428_777_653_1,
        -176.615_029_162_140_6,
        12.507_343_278_686_905,
        -0.138_571_095_265_720_12,
        9.984_369_578_019_572e-6,
        1.505_632_735_149_311_6e-7,
    ];
    if x < 0.5 {
        return (std::f64::consts::PI / (std::f64::consts::PI * x).sin()).ln() - ln_gamma(1.0 - x);
    }
    let x = x - 1.0;
    let mut a = C[0];
    let t = x + 7.5;
    for (i, c) in C.iter().enumerate().skip(1) {
        a += c / (x + i as f64);
    }
    0.5 * (2.0 * std::f64::consts::PI).ln() + (x + 0.5) * t.ln() - t + a.ln()
}

/// Continued fraction for the incomplete beta function (Numerical Recipes `betacf`).
fn beta_cf(a: f64, b: f64, x: f64) -> f64 {
    let (qab, qap, qam) = (a + b, a + 1.0, a - 1.0);
    let tiny = 1e-300;
    let mut c = 1.0;
    let mut d = 1.0 - qab * x / qap;
    if d.abs() < tiny {
        d = tiny;
    }
    d = 1.0 / d;
    let mut h = d;
    for m in 1..300 {
        let m = m as f64;
        let m2 = 2.0 * m;
        let aa = m * (b - m) * x / ((qam + m2) * (a + m2));
        d = 1.0 + aa * d;
        if d.abs() < tiny {
            d = tiny;
        }
        c = 1.0 + aa / c;
        if c.abs() < tiny {
            c = tiny;
        }
        d = 1.0 / d;
        h *= d * c;
        let aa = -(a + m) * (qab + m) * x / ((a + m2) * (qap + m2));
        d = 1.0 + aa * d;
        if d.abs() < tiny {
            d = tiny;
        }
        c = 1.0 + aa / c;
        if c.abs() < tiny {
            c = tiny;
        }
        d = 1.0 / d;
        let del = d * c;
        h *= del;
        if (del - 1.0).abs() < 1e-14 {
            break;
        }
    }
    h
}

/// Regularized incomplete beta I_x(a, b).
pub(crate) fn beta_inc(a: f64, b: f64, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let ln_bt = ln_gamma(a + b) - ln_gamma(a) - ln_gamma(b) + a * x.ln() + b * (1.0 - x).ln();
    let bt = ln_bt.exp();
    if x < (a + 1.0) / (a + b + 2.0) {
        bt * beta_cf(a, b, x) / a
    } else {
        1.0 - bt * beta_cf(b, a, 1.0 - x) / b
    }
}

/// Upper tail P(F > f) of the F distribution with (d1, d2) degrees of freedom.
pub(crate) fn f_sf(f: f64, d1: f64, d2: f64) -> f64 {
    if !f.is_finite() || f <= 0.0 {
        return if f.is_infinite() { 0.0 } else { 1.0 };
    }
    beta_inc(d2 / 2.0, d1 / 2.0, d2 / (d2 + d1 * f))
}

/// One-dimensional k-means (Lloyd's), started at evenly spaced quantiles. Returns the
/// centers in increasing order and each value's cluster index (into the sorted centers).
pub(crate) fn kmeans_1d(values: &[f64], k: usize) -> (Vec<f64>, Vec<usize>) {
    if k == 0 || values.is_empty() {
        return (Vec::new(), vec![0; values.len()]);
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let n = sorted.len();
    let mut centers: Vec<f64> = (0..k)
        .map(|i| sorted[((2 * i + 1) * n / (2 * k)).min(n - 1)])
        .collect();
    let mut labels = vec![0usize; values.len()];
    for _ in 0..100 {
        // Sorted centers: boundaries are midpoints.
        centers.sort_by(f64::total_cmp);
        let bounds: Vec<f64> = centers.windows(2).map(|w| (w[0] + w[1]) / 2.0).collect();
        let mut sums = vec![0.0; k];
        let mut counts = vec![0usize; k];
        for (i, &v) in values.iter().enumerate() {
            let c = bounds.partition_point(|&b| b < v);
            labels[i] = c;
            sums[c] += v;
            counts[c] += 1;
        }
        let mut moved = 0.0f64;
        for c in 0..k {
            if counts[c] > 0 {
                let nc = sums[c] / counts[c] as f64;
                moved = moved.max((nc - centers[c]).abs());
                centers[c] = nc;
            }
        }
        if moved < 1e-9 {
            break;
        }
    }
    (centers, labels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f_tail_matches_known_values() {
        // scipy.stats.f.sf(4.0, 1, 10) = 0.07339...; f.sf(10.0, 1, 9) = 0.011535...
        assert!((f_sf(4.0, 1.0, 10.0) - 0.073_388).abs() < 1e-4);
        assert!((f_sf(10.0, 1.0, 9.0) - 0.011_535).abs() < 1e-4);
    }

    #[test]
    fn kmeans_finds_three_groups() {
        let v: Vec<f64> = (0..300)
            .map(|i| (i % 3) as f64 * 10.0 + (i as f64 * 0.37).sin())
            .collect();
        let (c, _) = kmeans_1d(&v, 3);
        assert!((c[0] - 0.0).abs() < 1.0 && (c[1] - 10.0).abs() < 1.0 && (c[2] - 20.0).abs() < 1.0);
    }
}
