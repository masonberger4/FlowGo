//! Small numerical pieces: a bounded scalar minimiser, Student's t quantile,
//! two-column non-negative least squares and small symmetric inverses.

/// Brent's bounded minimiser, step for step as SciPy's `minimize_scalar(method="bounded")`
/// (`fminbound`), so a port lands on the same point. Returns `(x, f(x))`.
pub(crate) fn fminbound(f: impl Fn(f64) -> f64, lo: f64, hi: f64, xatol: f64) -> (f64, f64) {
    let sqrt_eps = 2.2e-16_f64.sqrt();
    let golden_mean = 0.5 * (3.0 - 5.0_f64.sqrt());
    let (mut a, mut b) = (lo, hi);
    let mut fulc = a + golden_mean * (b - a);
    let (mut nfc, mut xf) = (fulc, fulc);
    let (mut rat, mut e) = (0.0_f64, 0.0_f64);
    let mut fx = f(xf);
    let mut num = 1;
    let (mut ffulc, mut fnfc) = (fx, fx);
    let mut xm = 0.5 * (a + b);
    let mut tol1 = sqrt_eps * xf.abs() + xatol / 3.0;
    let mut tol2 = 2.0 * tol1;
    while (xf - xm).abs() > tol2 - 0.5 * (b - a) {
        let mut golden = true;
        if e.abs() > tol1 {
            golden = false;
            let mut r = (xf - nfc) * (fx - ffulc);
            let mut q = (xf - fulc) * (fx - fnfc);
            let mut p = (xf - fulc) * q - (xf - nfc) * r;
            q = 2.0 * (q - r);
            if q > 0.0 {
                p = -p;
            }
            q = q.abs();
            r = e;
            e = rat;
            if p.abs() < (0.5 * q * r).abs() && p > q * (a - xf) && p < q * (b - xf) {
                rat = p / q;
                let x = xf + rat;
                if (x - a) < tol2 || (b - x) < tol2 {
                    let si = sign(xm - xf) + if xm - xf == 0.0 { 1.0 } else { 0.0 };
                    rat = tol1 * si;
                }
            } else {
                golden = true;
            }
        }
        if golden {
            e = if xf >= xm { a - xf } else { b - xf };
            rat = golden_mean * e;
        }
        let si = sign(rat) + if rat == 0.0 { 1.0 } else { 0.0 };
        let x = xf + si * rat.abs().max(tol1);
        let fu = f(x);
        num += 1;
        if fu <= fx {
            if x >= xf {
                a = xf;
            } else {
                b = xf;
            }
            (fulc, ffulc) = (nfc, fnfc);
            (nfc, fnfc) = (xf, fx);
            (xf, fx) = (x, fu);
        } else {
            if x < xf {
                a = x;
            } else {
                b = x;
            }
            if fu <= fnfc || nfc == xf {
                (fulc, ffulc) = (nfc, fnfc);
                (nfc, fnfc) = (x, fu);
            } else if fu <= ffulc || fulc == xf || fulc == nfc {
                (fulc, ffulc) = (x, fu);
            }
        }
        xm = 0.5 * (a + b);
        tol1 = sqrt_eps * xf.abs() + xatol / 3.0;
        tol2 = 2.0 * tol1;
        if num >= 500 {
            break;
        }
    }
    (xf, fx)
}

fn sign(x: f64) -> f64 {
    if x > 0.0 {
        1.0
    } else if x < 0.0 {
        -1.0
    } else {
        0.0
    }
}

/// `ln Γ(x)` by the Lanczos approximation (g = 7, nine terms), good to about 1e-15.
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
        let pi = std::f64::consts::PI;
        return (pi / (pi * x).sin()).ln() - ln_gamma(1.0 - x);
    }
    let x = x - 1.0;
    let mut s = C[0];
    for (i, c) in C.iter().enumerate().skip(1) {
        s += c / (x + i as f64);
    }
    let t = x + 7.5;
    0.5 * (2.0 * std::f64::consts::PI).ln() + (x + 0.5) * t.ln() - t + s.ln()
}

/// Regularised incomplete beta I_x(a, b) by its continued fraction (Lentz).
fn inc_beta(a: f64, b: f64, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let front = (ln_gamma(a + b) - ln_gamma(a) - ln_gamma(b) + a * x.ln() + b * (1.0 - x).ln()).exp();
    if x > (a + 1.0) / (a + b + 2.0) {
        return 1.0 - inc_beta(b, a, 1.0 - x);
    }
    let tiny = 1e-300;
    let mut f = 1.0_f64;
    let mut c = 1.0_f64;
    let mut d = 0.0_f64;
    for i in 0..=400 {
        let m = (i / 2) as f64;
        let num = if i == 0 {
            1.0
        } else if i % 2 == 0 {
            m * (b - m) * x / ((a + 2.0 * m - 1.0) * (a + 2.0 * m))
        } else {
            -((a + m) * (a + b + m) * x) / ((a + 2.0 * m) * (a + 2.0 * m + 1.0))
        };
        d = 1.0 + num * d;
        if d.abs() < tiny {
            d = tiny;
        }
        d = 1.0 / d;
        c = 1.0 + num / c;
        if c.abs() < tiny {
            c = tiny;
        }
        let cd = c * d;
        f *= cd;
        if (1.0 - cd).abs() < 1e-15 {
            break;
        }
    }
    front * (f - 1.0) / a
}

/// Student's t distribution function with `df` degrees of freedom.
fn t_cdf(t: f64, df: f64) -> f64 {
    let x = df / (df + t * t);
    let tail = 0.5 * inc_beta(df / 2.0, 0.5, x);
    if t >= 0.0 { 1.0 - tail } else { tail }
}

/// The `p` quantile of Student's t (as SciPy's `stats.t.ppf`), by bisection to machine precision.
pub(crate) fn t_ppf(p: f64, df: f64) -> f64 {
    let (mut lo, mut hi) = (-1e3, 1e3);
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if t_cdf(mid, df) < p {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

/// The two coefficients [`nnls2`] found and the sums it found them from.
pub(crate) struct Nnls2 {
    pub(crate) c0: f64,
    pub(crate) c1: f64,
    /// Sum of a0².
    pub(crate) s00: f64,
    /// Sum of a0 × a1.
    pub(crate) s01: f64,
    /// Sum of a1².
    pub(crate) s11: f64,
    /// Sum of a0 × y.
    pub(crate) r0: f64,
    /// Sum of a1 × y.
    pub(crate) r1: f64,
    /// True when neither coefficient had to be held at 0.
    pub(crate) free: bool,
}

/// Non-negative least squares for two columns: the `(c0, c1) >= 0` minimising
/// `|y - c0*a0 - c1*a1|²` (the same answer as SciPy's `nnls` for two columns).
pub(crate) fn nnls2(a0: &[f64], a1: &[f64], y: &[f64]) -> Nnls2 {
    let dot = |u: &[f64], v: &[f64]| u.iter().zip(v).map(|(p, q)| p * q).sum::<f64>();
    let (s00, s01, s11) = (dot(a0, a0), dot(a0, a1), dot(a1, a1));
    let (r0, r1) = (dot(a0, y), dot(a1, y));
    let found = |c0: f64, c1: f64, free: bool| Nnls2 {
        c0,
        c1,
        s00,
        s01,
        s11,
        r0,
        r1,
        free,
    };
    let det = s00 * s11 - s01 * s01;
    if det > 0.0 {
        let c0 = (r0 * s11 - r1 * s01) / det;
        let c1 = (r1 * s00 - r0 * s01) / det;
        if c0 >= 0.0 && c1 >= 0.0 {
            return found(c0, c1, true);
        }
    }
    let sse = |c0: f64, c1: f64| {
        y.iter()
            .zip(a0.iter().zip(a1))
            .map(|(yi, (p, q))| (yi - c0 * p - c1 * q).powi(2))
            .sum::<f64>()
    };
    let only0 = if s00 > 0.0 { (r0 / s00).max(0.0) } else { 0.0 };
    let only1 = if s11 > 0.0 { (r1 / s11).max(0.0) } else { 0.0 };
    if sse(only0, 0.0) <= sse(0.0, only1) {
        found(only0, 0.0, false)
    } else {
        found(0.0, only1, false)
    }
}

/// Inverse of a small symmetric positive matrix by Gauss-Jordan; `None` when singular.
pub(crate) fn invert<const N: usize>(m: [[f64; N]; N]) -> Option<[[f64; N]; N]> {
    let mut a = m;
    let mut inv = [[0.0; N]; N];
    for (i, row) in inv.iter_mut().enumerate() {
        row[i] = 1.0;
    }
    for col in 0..N {
        let piv = (col..N).max_by(|&i, &j| a[i][col].abs().total_cmp(&a[j][col].abs()))?;
        if a[piv][col] == 0.0 || !a[piv][col].is_finite() {
            return None;
        }
        a.swap(col, piv);
        inv.swap(col, piv);
        let d = a[col][col];
        for k in 0..N {
            a[col][k] /= d;
            inv[col][k] /= d;
        }
        for r in 0..N {
            if r != col {
                let f = a[r][col];
                for k in 0..N {
                    a[r][k] -= f * a[col][k];
                    inv[r][k] -= f * inv[col][k];
                }
            }
        }
    }
    Some(inv)
}

/// Python's `format(x, ".{sig}g")`.
pub(crate) fn fmt_g(x: f64, sig: usize) -> String {
    if x == 0.0 || !x.is_finite() {
        return format!("{x}");
    }
    let exp = x.abs().log10().floor() as i32;
    let s = format!("{:.*e}", sig.saturating_sub(1), x);
    // Rounding may carry into the next decade: read the exponent back from the formatted text.
    let exp = s
        .split('e')
        .nth(1)
        .and_then(|e| e.parse::<i32>().ok())
        .unwrap_or(exp);
    if exp < -4 || exp >= sig as i32 {
        let (m, _) = s.split_once('e').unwrap_or((&s, ""));
        let m = trim_zeros(m);
        format!("{m}e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs())
    } else {
        let dec = (sig as i32 - 1 - exp).max(0) as usize;
        trim_zeros(&format!("{x:.dec$}")).to_string()
    }
}

fn trim_zeros(s: &str) -> &str {
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.')
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t_quantiles_match_tables() {
        assert!((t_ppf(0.975, 9.0) - 2.262_157_162_7).abs() < 1e-8);
        assert!((t_ppf(0.975, 2.0) - 4.302_652_729_7).abs() < 1e-8);
        assert!((t_ppf(0.975, 30.0) - 2.042_272_456_3).abs() < 1e-8);
    }

    #[test]
    fn fminbound_finds_parabola_minimum() {
        let (x, _) = fminbound(|x| (x - 1.234).powi(2), 0.0, 3.0, 1e-9);
        assert!((x - 1.234).abs() < 1e-8);
    }

    #[test]
    fn g_format_matches_python() {
        assert_eq!(fmt_g(1.67045, 3), "1.67");
        assert_eq!(fmt_g(0.000123456, 3), "0.000123");
        assert_eq!(fmt_g(1234.5, 3), "1.23e+03");
        assert_eq!(fmt_g(50.0, 3), "50");
        assert_eq!(fmt_g(5.0, 6), "5");
        assert_eq!(fmt_g(999.9, 3), "1e+03");
    }
}
