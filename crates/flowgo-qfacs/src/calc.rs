//! The numerical core: the Quantibrite bead curve, the one-site binding fit and
//! the total-binding (non-specific) fit.

use serde::{Deserialize, Serialize};

use crate::num::{fminbound, invert, nnls2, t_ppf};
use crate::setup::pos;

/// The four Quantibrite PE bead levels, lowest first.
pub const BEAD_LABELS: [&str; 4] = ["Low", "Med-Low", "Med-High", "High"];

/// A bead run's calibration line: log10(gMFI) = slope * log10(PE per bead) + intercept.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BeadCurve {
    /// Bead run ID.
    pub bead_run: String,
    /// PE molecules per bead of each level (the lot's values), Low to High.
    pub pe: [f64; 4],
    /// Measured gMFI of each level.
    pub gmfi: [f64; 4],
    /// Slope of the log-log line.
    pub slope: f64,
    /// Intercept of the log-log line.
    pub intercept: f64,
    /// R² of the log-log line.
    pub r2: f64,
    /// Back-calculated PE over the lot value, per level.
    pub recovery: [f64; 4],
    /// "PASS" or a "CHECK: ..." message.
    pub qc: String,
}

impl BeadCurve {
    /// Lowest bead gMFI.
    pub fn gmfi_min(&self) -> f64 {
        self.gmfi.iter().copied().fold(f64::INFINITY, f64::min)
    }

    /// Highest bead gMFI.
    pub fn gmfi_max(&self) -> f64 {
        self.gmfi.iter().copied().fold(f64::NEG_INFINITY, f64::max)
    }

    /// PE molecules per cell for a gMFI; `None` for a gMFI that is not positive.
    pub fn pe_per_cell(&self, gmfi: f64) -> Option<f64> {
        (gmfi > 0.0).then(|| 10f64.powf((gmfi.log10() - self.intercept) / self.slope))
    }
}

/// Fits the bead line over the four peaks. `None` when a value is not positive.
pub fn fit_beads(bead_run: &str, pe: [f64; 4], gmfi: [f64; 4], r2_min: f64) -> Option<BeadCurve> {
    if pe.iter().chain(&gmfi).any(|v| !pos(*v)) {
        return None;
    }
    let x = pe.map(f64::log10);
    let y = gmfi.map(f64::log10);
    let mx = x.iter().sum::<f64>() / 4.0;
    let my = y.iter().sum::<f64>() / 4.0;
    let sxy: f64 = x.iter().zip(&y).map(|(a, b)| (a - mx) * (b - my)).sum();
    let sxx: f64 = x.iter().map(|a| (a - mx).powi(2)).sum();
    let slope = sxy / sxx;
    let intercept = my - slope * mx;
    let ss_res: f64 = x
        .iter()
        .zip(&y)
        .map(|(a, b)| (b - slope * a - intercept).powi(2))
        .sum();
    let ss_tot: f64 = y.iter().map(|b| (b - my).powi(2)).sum();
    let r2 = 1.0 - ss_res / ss_tot;
    let mut recovery = [0.0; 4];
    for k in 0..4 {
        recovery[k] = 10f64.powf((y[k] - intercept) / slope) / pe[k];
    }
    let bad: Vec<&str> = (0..4)
        .filter(|&k| !(0.8..=1.2).contains(&recovery[k]))
        .map(|k| BEAD_LABELS[k])
        .collect();
    let qc = if r2 < r2_min {
        format!("CHECK: R² {r2:.4} below {r2_min}")
    } else if !bad.is_empty() {
        format!("CHECK: recovery outside 80-120% for {}", bad.join(", "))
    } else {
        "PASS".to_string()
    };
    Some(BeadCurve {
        bead_run: bead_run.to_string(),
        pe,
        gmfi,
        slope,
        intercept,
        r2,
        recovery,
        qc,
    })
}

/// Which binding model a fit used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Model {
    /// One-site fit Bmax*C/(Kd+C) on isotype-subtracted ABC.
    Isotype,
    /// Total-binding fit Bmax*C/(Kd+C) + NS*C on ABC, without isotype subtraction.
    #[serde(rename = "NS")]
    Ns,
}

impl Model {
    /// Short label, as the results workbook shows it.
    pub fn label(self) -> &'static str {
        match self {
            Model::Isotype => "isotype subtracted",
            Model::Ns => "NS fit",
        }
    }
}

/// One binding fit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FitResult {
    /// Points fitted.
    pub n: usize,
    /// Model used.
    pub model: Model,
    /// Bmax (y units).
    pub bmax: Option<f64>,
    /// Kd (concentration units, µg/mL).
    pub kd: Option<f64>,
    /// Standard error of Bmax.
    pub bmax_se: Option<f64>,
    /// Standard error of Kd.
    pub kd_se: Option<f64>,
    /// 95% interval of Bmax.
    pub bmax_ci: Option<(f64, f64)>,
    /// 95% interval of Kd (lower end at least 0).
    pub kd_ci: Option<(f64, f64)>,
    /// R² of the fit.
    pub r2: Option<f64>,
    /// The best Kd sat at the end of the search grid.
    pub at_bound: bool,
    /// Not determined: no saturable binding found.
    pub nd: bool,
    /// Messages from the fit.
    pub flags: Vec<String>,
    /// NS model only: non-specific slope (y units per µg/mL).
    pub ns: Option<f64>,
    /// Standard error of NS.
    pub ns_se: Option<f64>,
    /// 95% interval of NS (lower end at least 0).
    pub ns_ci: Option<(f64, f64)>,
}

impl FitResult {
    fn empty(n: usize, model: Model) -> Self {
        FitResult {
            n,
            model,
            bmax: None,
            kd: None,
            bmax_se: None,
            kd_se: None,
            bmax_ci: None,
            kd_ci: None,
            r2: None,
            at_bound: false,
            nd: false,
            flags: Vec::new(),
            ns: None,
            ns_se: None,
            ns_ci: None,
        }
    }

    /// The fitted curve at concentration `c`.
    pub fn predict(&self, c: f64) -> Option<f64> {
        Some(self.bmax? * c / (self.kd? + c) + self.ns.unwrap_or(0.0) * c)
    }
}

fn hyper(x: &[f64], kd: f64) -> Vec<f64> {
    x.iter().map(|c| c / (kd + c)).collect()
}

fn bmax_for(kd: f64, x: &[f64], y: &[f64]) -> f64 {
    let f = hyper(x, kd);
    let num: f64 = y.iter().zip(&f).map(|(a, b)| a * b).sum();
    let den: f64 = f.iter().map(|b| b * b).sum();
    (num / den).max(0.0)
}

fn one_site_sse(logkd: f64, x: &[f64], y: &[f64]) -> f64 {
    let kd = 10f64.powf(logkd);
    let b = bmax_for(kd, x, y);
    x.iter().zip(y).map(|(c, v)| (v - b * c / (kd + c)).powi(2)).sum()
}

fn ns_linear(kd: f64, x: &[f64], y: &[f64]) -> (f64, f64) {
    nnls2(&hyper(x, kd), x, y)
}

fn ns_sse(logkd: f64, x: &[f64], y: &[f64]) -> f64 {
    let kd = 10f64.powf(logkd);
    let (b, ns) = ns_linear(kd, x, y);
    x.iter()
        .zip(y)
        .map(|(c, v)| (v - b * c / (kd + c) - ns * c).powi(2))
        .sum()
}

/// Grid over log Kd from xmax*1e-4 to xmax*1e2 (241 points), then a bounded refinement
/// between the neighbours of the best grid point. Returns (log Kd, at bound).
fn search(x: &[f64], sse: impl Fn(f64) -> f64) -> (f64, bool) {
    let xmax = x.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let (lo, hi) = (xmax.log10() - 4.0, xmax.log10() + 2.0);
    let grid: Vec<f64> = (0..241).map(|i| lo + (hi - lo) * i as f64 / 240.0).collect();
    let vals: Vec<f64> = grid.iter().map(|&g| sse(g)).collect();
    let mut i = 0;
    for (k, v) in vals.iter().enumerate() {
        if *v < vals[i] {
            i = k;
        }
    }
    let a = grid[i.saturating_sub(1)];
    let b = grid[(i + 1).min(grid.len() - 1)];
    let (xo, fo) = fminbound(&sse, a, b, 1e-9);
    let logkd = if fo <= vals[i] { xo } else { grid[i] };
    (logkd, i == 0 || i == grid.len() - 1)
}

fn r2_of(y: &[f64], pred: &[f64]) -> (f64, Option<f64>) {
    let sse: f64 = y.iter().zip(pred).map(|(a, b)| (a - b).powi(2)).sum();
    let mean = y.iter().sum::<f64>() / y.len() as f64;
    let sst: f64 = y.iter().map(|a| (a - mean).powi(2)).sum();
    (sse, (sst > 0.0).then(|| 1.0 - sse / sst))
}

fn is_nd(res: &FitResult, y: &[f64]) -> bool {
    let bmax = res.bmax.unwrap_or(0.0);
    let ymax = y.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    bmax <= 0.0
        || ymax <= 0.0
        || res.r2.is_some_and(|r| r < 0.0)
        || res.bmax_ci.is_some_and(|(lo, _)| lo <= 0.0)
}

/// Least-squares fit of y = Bmax*C/(Kd + C). For any Kd the best Bmax is linear, so the search is
/// one-dimensional in log Kd. SEs from (J'J)⁻¹·s², s² = SSE/(n-2); 95% CI = ± t(0.975, n-2)·SE.
pub fn one_site_fit(conc: &[f64], y: &[f64]) -> FitResult {
    let n = conc.len();
    let mut res = FitResult::empty(n, Model::Isotype);
    if n < 4 {
        res.flags.push("too few points to fit".into());
        res.nd = true;
        return res;
    }
    let (logkd, at_bound) = search(conc, |g| one_site_sse(g, conc, y));
    let kd = 10f64.powf(logkd);
    let bmax = bmax_for(kd, conc, y);
    res.at_bound = at_bound;
    let pred: Vec<f64> = conc.iter().map(|c| bmax * c / (kd + c)).collect();
    let (sse, r2) = r2_of(y, &pred);
    res.r2 = r2;
    res.bmax = Some(bmax);
    res.kd = Some(kd);
    let mut jtj = [[0.0; 2]; 2];
    for c in conc {
        let j = [c / (kd + c), -bmax * c / (kd + c).powi(2)];
        for p in 0..2 {
            for q in 0..2 {
                jtj[p][q] += j[p] * j[q];
            }
        }
    }
    let s2 = sse / (n as f64 - 2.0);
    let t = t_ppf(0.975, n as f64 - 2.0);
    match invert(jtj) {
        Some(cov) => {
            let (bse, kse) = ((cov[0][0] * s2).max(0.0).sqrt(), (cov[1][1] * s2).max(0.0).sqrt());
            res.bmax_se = Some(bse);
            res.kd_se = Some(kse);
            res.bmax_ci = Some((bmax - t * bse, bmax + t * bse));
            res.kd_ci = Some(((kd - t * kse).max(0.0), kd + t * kse));
        }
        None => res.flags.push("fit covariance could not be computed".into()),
    }
    res.nd = is_nd(&res, y);
    res
}

/// Least-squares fit of the total-binding model y = Bmax*C/(Kd + C) + NS*C with Bmax, Kd, NS >= 0.
/// For any Kd the best (Bmax, NS) is a two-column non-negative least squares problem.
/// SEs from (J'J)⁻¹·s², s² = SSE/(n-3); 95% CI = ± t(0.975, n-3)·SE.
pub fn ns_fit(conc: &[f64], y: &[f64]) -> FitResult {
    let n = conc.len();
    let mut res = FitResult::empty(n, Model::Ns);
    if n < 5 {
        res.flags.push("too few points to fit".into());
        res.nd = true;
        return res;
    }
    let (logkd, at_bound) = search(conc, |g| ns_sse(g, conc, y));
    let kd = 10f64.powf(logkd);
    let (bmax, ns) = ns_linear(kd, conc, y);
    res.at_bound = at_bound;
    let pred: Vec<f64> = conc.iter().map(|c| bmax * c / (kd + c) + ns * c).collect();
    let (sse, r2) = r2_of(y, &pred);
    res.r2 = r2;
    res.bmax = Some(bmax);
    res.kd = Some(kd);
    res.ns = Some(ns);
    let mut jtj = [[0.0; 3]; 3];
    for c in conc {
        let j = [c / (kd + c), -bmax * c / (kd + c).powi(2), *c];
        for p in 0..3 {
            for q in 0..3 {
                jtj[p][q] += j[p] * j[q];
            }
        }
    }
    let s2 = sse / (n as f64 - 3.0);
    let t = t_ppf(0.975, n as f64 - 3.0);
    match invert(jtj) {
        Some(cov) => {
            let se = [0, 1, 2].map(|k| (cov[k][k] * s2).max(0.0).sqrt());
            res.bmax_se = Some(se[0]);
            res.kd_se = Some(se[1]);
            res.ns_se = Some(se[2]);
            res.bmax_ci = Some((bmax - t * se[0], bmax + t * se[0]));
            res.kd_ci = Some(((kd - t * se[1]).max(0.0), kd + t * se[1]));
            res.ns_ci = Some(((ns - t * se[2]).max(0.0), ns + t * se[2]));
        }
        None => res.flags.push("fit covariance could not be computed".into()),
    }
    res.nd = is_nd(&res, y);
    res
}
