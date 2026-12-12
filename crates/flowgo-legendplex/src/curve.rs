//! Four- and five-parameter logistic standard curves.

use serde::{Deserialize, Serialize};

use crate::num::{f_sf, levenberg_marquardt, sum_sq};

/// The fitted curve's form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Model {
    /// y = d + (a - d) / (1 + (x / c)^b)
    FourPl,
    /// y = d + (a - d) / (1 + (x / c)^b)^g
    FivePl,
}

/// Which model to fit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelChoice {
    /// Fit both; keep 5PL when an F-test on the residuals prefers it (p < 0.05), else 4PL.
    /// BioLegend's software does this by default (its manual, 02-0022-02).
    #[default]
    Auto,
    /// Four-parameter logistic.
    FourPl,
    /// Five-parameter logistic.
    FivePl,
}

/// A fitted standard curve: reporter MFI as a function of concentration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Curve {
    /// Which form was fitted.
    pub model: Model,
    /// Response at zero concentration.
    pub a: f64,
    /// Slope (Hill) factor.
    pub b: f64,
    /// Inflection concentration.
    pub c: f64,
    /// Response at infinite concentration.
    pub d: f64,
    /// Asymmetry; 1 for 4PL.
    pub g: f64,
    /// R² on log10 MFI, the scale the curve is fitted on.
    pub r2: f64,
    /// Points fitted.
    pub n: usize,
    /// F-test p-value of 5PL against 4PL, when both were fitted.
    pub f_test_p: Option<f64>,
}

impl Curve {
    /// MFI at concentration `x`.
    pub fn mfi(&self, x: f64) -> f64 {
        eval(&[self.a, self.d, self.c.ln(), self.b, self.g.ln()], x)
    }

    /// Concentration giving MFI `y`; `None` outside the curve's range (a, d).
    pub fn concentration(&self, y: f64) -> Option<f64> {
        let (lo, hi) = if self.a < self.d {
            (self.a, self.d)
        } else {
            (self.d, self.a)
        };
        if !(y > lo && y < hi) {
            return None;
        }
        let t = ((self.a - self.d) / (y - self.d)).powf(1.0 / self.g) - 1.0;
        if t <= 0.0 {
            return Some(0.0);
        }
        let x = self.c * t.powf(1.0 / self.b);
        x.is_finite().then_some(x)
    }
}

/// Parameters [a, d, ln c, b, ln g].
fn eval(p: &[f64], x: f64) -> f64 {
    let (a, d, c, b, g) = (p[0], p[1], p[2].exp(), p[3], p[4].exp());
    if x <= 0.0 {
        return a;
    }
    d + (a - d) / (1.0 + (x / c).powf(b)).powf(g)
}

fn fit_one(xs: &[f64], ys: &[f64], five: bool) -> Option<(Vec<f64>, f64)> {
    let ly: Vec<f64> = ys.iter().map(|y| y.max(1e-3).log10()).collect();
    let ymin = ys.iter().copied().fold(f64::INFINITY, f64::min).max(1e-3);
    let ymax = ys
        .iter()
        .copied()
        .fold(f64::NEG_INFINITY, f64::max)
        .max(ymin * 1.01);
    let pos: Vec<f64> = xs.iter().copied().filter(|x| *x > 0.0).collect();
    if pos.is_empty() {
        return None;
    }
    let gm = (pos.iter().map(|x| x.ln()).sum::<f64>() / pos.len() as f64).exp();
    let mut best: Option<(Vec<f64>, f64)> = None;
    for c0 in [gm, gm * 10.0, gm / 10.0] {
        for b0 in [0.7, 1.0, 1.5] {
            for dscale in [1.2, 3.0] {
                let mut p = vec![ymin * 0.9, ymax * dscale, c0.ln(), b0, 0.0];
                let n = if five { 5 } else { 4 };
                let resid = |q: &[f64], r: &mut Vec<f64>| {
                    r.clear();
                    let mut full = [0.0; 5];
                    full[..n].copy_from_slice(q);
                    if !five {
                        full[4] = 0.0;
                    }
                    if q[3] <= 0.0 || q[3] > 20.0 || full[4].abs() > 5.0 {
                        return false;
                    }
                    for (x, l) in xs.iter().zip(&ly) {
                        let f = eval(&full, *x);
                        if f.is_nan() || f <= 0.0 {
                            return false;
                        }
                        r.push(l - f.log10());
                    }
                    true
                };
                let Some(cost) = levenberg_marquardt(&mut p[..n], resid, 500) else {
                    continue;
                };
                if best.as_ref().is_none_or(|(_, c)| cost < *c) {
                    best = Some((p, cost));
                }
            }
        }
    }
    best
}

/// Fits a standard curve to (concentration, MFI) points, every replicate a point; points at
/// zero concentration are skipped (C0 sets the limit of detection, not the curve). Fitted by
/// least squares on log10 MFI, so each standard weighs the same whatever its MFI: FlowGo's
/// choice, BioLegend's manual does not say how its software weights. `None` with fewer than
/// four usable points.
pub fn fit_curve(points: &[(f64, f64)], choice: ModelChoice) -> Option<Curve> {
    let (xs, ys): (Vec<f64>, Vec<f64>) = points
        .iter()
        .copied()
        .filter(|(x, y)| *x > 0.0 && x.is_finite() && y.is_finite())
        .unzip();
    let n = xs.len();
    let distinct = {
        let mut v = xs.clone();
        v.sort_by(f64::total_cmp);
        v.dedup();
        v.len()
    };
    if n < 4 || distinct < 4 {
        return None;
    }
    let four = fit_one(&xs, &ys, false);
    let five = if distinct >= 5 && choice != ModelChoice::FourPl {
        fit_one(&xs, &ys, true)
    } else {
        None
    };
    let f_test_p = match (&four, &five) {
        (Some((_, s4)), Some((_, s5))) if n > 5 => {
            let df5 = (n - 5) as f64;
            let f = if *s5 <= 0.0 {
                f64::INFINITY
            } else {
                ((s4 - s5).max(0.0) / 1.0) / (s5 / df5)
            };
            Some(f_sf(f, 1.0, df5))
        }
        _ => None,
    };
    let use_five = match choice {
        ModelChoice::FourPl => false,
        ModelChoice::FivePl => five.is_some(),
        ModelChoice::Auto => five.is_some() && f_test_p.is_some_and(|p| p < 0.05),
    };
    let (p, sse, model) = if use_five {
        let (p, s) = five?;
        (p, s, Model::FivePl)
    } else {
        let (p, s) = four.or(five.map(|(mut p, s)| {
            p[4] = 0.0;
            (p, s)
        }))?;
        (p, s, Model::FourPl)
    };
    let ly: Vec<f64> = ys.iter().map(|y| y.max(1e-3).log10()).collect();
    let mean = ly.iter().sum::<f64>() / n as f64;
    let sst = sum_sq(&ly.iter().map(|l| l - mean).collect::<Vec<_>>());
    let r2 = if sst > 0.0 { 1.0 - sse / sst } else { f64::NAN };
    Some(Curve {
        model,
        a: p[0],
        b: p[3],
        c: p[2].exp(),
        d: p[1],
        g: if model == Model::FivePl { p[4].exp() } else { 1.0 },
        r2,
        n,
        f_test_p,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn standards(curve: &Curve) -> Vec<(f64, f64)> {
        (1..=7)
            .flat_map(|i| {
                let x = 10_000.0 / 4f64.powi(7 - i);
                [(x, curve.mfi(x) * 1.01), (x, curve.mfi(x) * 0.99)]
            })
            .collect()
    }

    #[test]
    fn recovers_a_five_pl_curve() {
        let truth = Curve {
            model: Model::FivePl,
            a: 40.0,
            b: 1.1,
            c: 900.0,
            d: 30_000.0,
            g: 0.6,
            r2: 1.0,
            n: 0,
            f_test_p: None,
        };
        let c = fit_curve(&standards(&truth), ModelChoice::FivePl).unwrap();
        for x in [5.0, 50.0, 500.0, 5000.0] {
            let y = truth.mfi(x);
            let back = c.concentration(y).unwrap();
            assert!((back / x - 1.0).abs() < 0.05, "x {x} back {back}");
        }
        assert!(c.r2 > 0.999);
    }

    #[test]
    fn auto_prefers_four_pl_on_symmetric_data() {
        let truth = Curve {
            model: Model::FourPl,
            a: 40.0,
            b: 1.0,
            c: 900.0,
            d: 30_000.0,
            g: 1.0,
            r2: 1.0,
            n: 0,
            f_test_p: None,
        };
        let c = fit_curve(&standards(&truth), ModelChoice::Auto).unwrap();
        assert_eq!(c.model, Model::FourPl);
        assert!(c.f_test_p.is_some());
    }

    #[test]
    fn inverse_outside_range_is_none() {
        let c = Curve {
            model: Model::FourPl,
            a: 40.0,
            b: 1.0,
            c: 900.0,
            d: 30_000.0,
            g: 1.0,
            r2: 1.0,
            n: 0,
            f_test_p: None,
        };
        assert!(c.concentration(30.0).is_none());
        assert!(c.concentration(31_000.0).is_none());
        assert!((c.concentration(c.mfi(123.0)).unwrap() - 123.0).abs() < 1e-6);
    }
}
