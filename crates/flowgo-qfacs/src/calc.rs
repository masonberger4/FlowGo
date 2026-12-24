//! The numerical core: the Quantibrite bead curve, the one-site binding fit and
//! the total-binding (non-specific) fit.

use serde::{Deserialize, Serialize};

use crate::num::{Nnls2, fminbound, invert, nnls2, t_ppf};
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

    /// The sums behind the line.
    pub fn work(&self) -> BeadWork {
        BeadWork::of(self.pe, self.gmfi)
    }

    /// PE molecules per cell for a gMFI; `None` for a gMFI that is not positive.
    pub fn pe_per_cell(&self, gmfi: f64) -> Option<f64> {
        (gmfi > 0.0).then(|| 10f64.powf((gmfi.log10() - self.intercept) / self.slope))
    }
}

/// The sums a bead line is fitted from, x = log10(PE per bead) and y = log10(gMFI).
#[derive(Debug, Clone, PartialEq)]
pub struct BeadWork {
    /// x of each level.
    pub x: [f64; 4],
    /// y of each level.
    pub y: [f64; 4],
    /// Mean x.
    pub mean_x: f64,
    /// Mean y.
    pub mean_y: f64,
    /// Sum of (x − mean x) × (y − mean y).
    pub sxy: f64,
    /// Sum of (x − mean x)².
    pub sxx: f64,
    /// Slope: `sxy / sxx`.
    pub slope: f64,
    /// Intercept: `mean_y - slope * mean_x`.
    pub intercept: f64,
    /// Sum of the squared distances of y from the line.
    pub ss_res: f64,
    /// Sum of the squared distances of y from its mean.
    pub ss_tot: f64,
}

impl BeadWork {
    fn of(pe: [f64; 4], gmfi: [f64; 4]) -> BeadWork {
        let x = pe.map(f64::log10);
        let y = gmfi.map(f64::log10);
        let mean_x = x.iter().sum::<f64>() / 4.0;
        let mean_y = y.iter().sum::<f64>() / 4.0;
        let sxy: f64 = x.iter().zip(&y).map(|(a, b)| (a - mean_x) * (b - mean_y)).sum();
        let sxx: f64 = x.iter().map(|a| (a - mean_x).powi(2)).sum();
        let slope = sxy / sxx;
        let intercept = mean_y - slope * mean_x;
        let ss_res: f64 = x
            .iter()
            .zip(&y)
            .map(|(a, b)| (b - slope * a - intercept).powi(2))
            .sum();
        let ss_tot: f64 = y.iter().map(|b| (b - mean_y).powi(2)).sum();
        BeadWork {
            x,
            y,
            mean_x,
            mean_y,
            sxy,
            sxx,
            slope,
            intercept,
            ss_res,
            ss_tot,
        }
    }
}

/// Fits the bead line over the four peaks. `None` when a value is not positive.
pub fn fit_beads(bead_run: &str, pe: [f64; 4], gmfi: [f64; 4], r2_min: f64) -> Option<BeadCurve> {
    if pe.iter().chain(&gmfi).any(|v| !pos(*v)) {
        return None;
    }
    let work = BeadWork::of(pe, gmfi);
    let (y, slope, intercept) = (work.y, work.slope, work.intercept);
    let r2 = 1.0 - work.ss_res / work.ss_tot;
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

/// The sums behind the best Bmax at a Kd: of y × f and of f², with f = C/(Kd + C).
fn bmax_sums(kd: f64, x: &[f64], y: &[f64]) -> (f64, f64) {
    let f = hyper(x, kd);
    let num: f64 = y.iter().zip(&f).map(|(a, b)| a * b).sum();
    let den: f64 = f.iter().map(|b| b * b).sum();
    (num, den)
}

fn bmax_for(kd: f64, x: &[f64], y: &[f64]) -> f64 {
    let (num, den) = bmax_sums(kd, x, y);
    (num / den).max(0.0)
}

fn one_site_sse(logkd: f64, x: &[f64], y: &[f64]) -> f64 {
    let kd = 10f64.powf(logkd);
    let b = bmax_for(kd, x, y);
    x.iter().zip(y).map(|(c, v)| (v - b * c / (kd + c)).powi(2)).sum()
}

fn ns_solve(kd: f64, x: &[f64], y: &[f64]) -> Nnls2 {
    nnls2(&hyper(x, kd), x, y)
}

fn ns_linear(kd: f64, x: &[f64], y: &[f64]) -> (f64, f64) {
    let solved = ns_solve(kd, x, y);
    (solved.c0, solved.c1)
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

/// How far the points are from the curve and from their mean.
struct Spread {
    sse: f64,
    mean: f64,
    sst: f64,
}

impl Spread {
    fn of(y: &[f64], pred: &[f64]) -> Spread {
        let sse: f64 = y.iter().zip(pred).map(|(a, b)| (a - b).powi(2)).sum();
        let mean = y.iter().sum::<f64>() / y.len() as f64;
        let sst: f64 = y.iter().map(|a| (a - mean).powi(2)).sum();
        Spread { sse, mean, sst }
    }

    fn r2(&self) -> Option<f64> {
        (self.sst > 0.0).then(|| 1.0 - self.sse / self.sst)
    }
}

/// Why a fit counts as not determined (ND).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NdReason {
    /// The best Bmax is 0.
    NoBmax,
    /// No point is above 0.
    NoSignal,
    /// R² is below 0: the points' mean fits better than the curve.
    WorseThanMean,
    /// The 95% interval of Bmax reaches 0.
    IntervalReachesZero,
}

fn nd_reasons(res: &FitResult, y: &[f64]) -> Vec<NdReason> {
    let bmax = res.bmax.unwrap_or(0.0);
    let ymax = y.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    [
        (bmax <= 0.0, NdReason::NoBmax),
        (ymax <= 0.0, NdReason::NoSignal),
        (res.r2.is_some_and(|r| r < 0.0), NdReason::WorseThanMean),
        (
            res.bmax_ci.is_some_and(|(lo, _)| lo <= 0.0),
            NdReason::IntervalReachesZero,
        ),
    ]
    .into_iter()
    .filter_map(|(holds, why)| holds.then_some(why))
    .collect()
}

fn is_nd(res: &FitResult, y: &[f64]) -> bool {
    !nd_reasons(res, y).is_empty()
}

/// How the best Bmax, and NS with it, follow from the points at the fitted Kd.
#[derive(Debug, Clone, PartialEq)]
pub enum LinearWork {
    /// Bmax = `yf / ff`, or 0 when that is negative.
    OneSite {
        /// Sum of y × f.
        yf: f64,
        /// Sum of f².
        ff: f64,
    },
    /// Bmax and NS together.
    Total {
        /// Sum of f².
        ff: f64,
        /// Sum of f × C.
        fc: f64,
        /// Sum of C².
        cc: f64,
        /// Sum of y × f.
        yf: f64,
        /// Sum of y × C.
        yc: f64,
        /// True when both came out at 0 or above. Otherwise one of them is held at 0.
        free: bool,
    },
}

/// One Kd with the best Bmax and NS at it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TriedKd {
    /// The Kd.
    pub kd: f64,
    /// The best Bmax at it.
    pub bmax: f64,
    /// The best NS at it, 0 without the term.
    pub ns: f64,
    /// The sum of squared distances that leaves.
    pub sse: f64,
}

/// The working of a fit, redone at its Kd by the functions that fitted it.
#[derive(Debug, Clone, PartialEq)]
pub struct FitWork {
    /// f = C/(Kd + C) of each point.
    pub share: Vec<f64>,
    /// The curve at each point.
    pub curve: Vec<f64>,
    /// Bmax and NS from the points.
    pub linear: LinearWork,
    /// Sum of the squared distances of the points from the curve.
    pub sse: f64,
    /// Mean y.
    pub mean: f64,
    /// Sum of the squared distances of the points from their mean.
    pub sst: f64,
    /// The t quantile of the 95% intervals.
    pub t: f64,
    /// The fitted Kd in the middle of others near it.
    pub tried: Vec<TriedKd>,
    /// Why the fit is not determined, when it is not.
    pub nd: Vec<NdReason>,
}

/// Kds to compare the fitted one with, as shares of it.
const NEAR: [f64; 5] = [0.8, 0.99, 1.0, 1.01, 1.25];

/// The working of `fit`, which must be the fit of these points. `None` when nothing was fitted.
pub fn fit_work(fit: &FitResult, conc: &[f64], y: &[f64]) -> Option<FitWork> {
    let (kd, _) = (fit.kd?, fit.bmax?);
    let ns = fit.model == Model::Ns;
    let curve: Vec<f64> = conc.iter().map(|c| fit.predict(*c)).collect::<Option<_>>()?;
    let spread = Spread::of(y, &curve);
    let linear = if ns {
        let s = ns_solve(kd, conc, y);
        LinearWork::Total {
            ff: s.s00,
            fc: s.s01,
            cc: s.s11,
            yf: s.r0,
            yc: s.r1,
            free: s.free,
        }
    } else {
        let (yf, ff) = bmax_sums(kd, conc, y);
        LinearWork::OneSite { yf, ff }
    };
    let tried = NEAR
        .iter()
        .map(|share| {
            let kd = kd * share;
            let (bmax, slope) = if ns {
                ns_linear(kd, conc, y)
            } else {
                (bmax_for(kd, conc, y), 0.0)
            };
            let sse = conc
                .iter()
                .zip(y)
                .map(|(c, v)| (v - (bmax * c / (kd + c) + slope * c)).powi(2))
                .sum();
            TriedKd {
                kd,
                bmax,
                ns: slope,
                sse,
            }
        })
        .collect();
    let parameters = if ns { 3.0 } else { 2.0 };
    Some(FitWork {
        share: hyper(conc, kd),
        curve,
        linear,
        sse: spread.sse,
        mean: spread.mean,
        sst: spread.sst,
        t: t_ppf(0.975, conc.len() as f64 - parameters),
        tried,
        nd: nd_reasons(fit, y),
    })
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
    let spread = Spread::of(y, &pred);
    let sse = spread.sse;
    res.r2 = spread.r2();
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
    let spread = Spread::of(y, &pred);
    let sse = spread.sse;
    res.r2 = spread.r2();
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
