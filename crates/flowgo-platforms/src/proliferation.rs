//! Proliferation: how far a population has divided, fitted to a histogram of
//! a dye that halves with each division (CFSE, CellTrace and the like), like
//! FlowJo's Proliferation platform.
//!
//! The model, as FlowJo's documentation describes it:
//!
//! * one peak per generation, generation 0 being the undivided cells at the
//!   brightest peak;
//! * each generation's peak sits at a fixed fraction of the one before, the
//!   peak ratio, close to 0.5 since each division halves the dye;
//! * every peak has the same CV.
//!
//! Each of the generation 0 position, the ratio and the CV can be fixed, as
//! FlowJo's "Zero", "Ratio" and "CV" constraints fix them; what is not fixed
//! is fitted. The count of each generation is then fitted for that peak
//! layout (a non-negative least squares, so no generation goes below zero).
//!
//! The statistics follow FlowJo's documented formulas (see [`Indices`]), and
//! [`indices`] reproduces the worked example of FlowJo's documentation to the
//! last digit (tests/proliferation.rs).
//!
//! FlowGo's own choices, not checked against FlowJo since none of Mase's
//! workspaces holds a proliferation analysis:
//!
//! * The histogram is of log10 fluorescence: the caller bins `log10(value)`
//!   of the events on the scale (see [`Histogram::from_values`]). Each peak is
//!   a normal curve on that axis, which is a log-normal peak in fluorescence.
//! * The CV is the CV of a peak in fluorescence, not on the log axis; a peak
//!   of CV `cv` has a standard deviation of `sqrt(ln(1 + cv²)) / ln 10`
//!   decades.
//! * Counts are fitted with Poisson weights, as the cell cycle fits are.
//! * A generation's count is its peak's events inside the histogram, so the
//!   generation counts add up to about the events on the histogram.

use crate::Histogram;
use crate::fit::{Searched, levenberg_marquardt, normal_mass, solve, weighted};

/// The lowest and highest peak ratio the fit may reach.
pub const RATIO_RANGE: (f64, f64) = (0.2, 0.8);
/// The lowest and highest peak CV the fit may reach.
pub const CV_RANGE: (f64, f64) = (0.005, 2.0);
/// The most generations a fit models, generation 0 included.
pub const MAX_PEAKS: usize = 16;

/// How a proliferation model is fitted. `None` fits a value; `Some` fixes it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// Generation 0 (undivided) peak, in log10 fluorescence, for example the
    /// mean of an unstimulated control's peak (FlowJo's "Zero" constraint).
    /// Left free, the fit starts at the brightest clear peak.
    pub generation0: Option<f64>,
    /// The ratio of each peak's fluorescence to the one before it.
    pub ratio: Option<f64>,
    /// The CV of every peak, in fluorescence (0.3 is 30%).
    pub cv: Option<f64>,
    /// How many generations to model, generation 0 included. `None` models
    /// every generation whose peak falls on the histogram, up to
    /// [`MAX_PEAKS`].
    pub peaks: Option<usize>,
}

impl Default for Settings {
    /// Everything fitted, with as many peaks as fit on the histogram.
    fn default() -> Self {
        Self {
            generation0: None,
            ratio: None,
            cv: None,
            peaks: None,
        }
    }
}

/// One fitted generation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Generation {
    /// 0 for undivided cells, 1 after one division, and so on.
    pub index: usize,
    /// The peak's position, in log10 fluorescence.
    pub log_mean: f64,
    /// The peak's position in fluorescence, `10^log_mean`.
    pub mean: f64,
    /// Fitted events of this generation.
    pub count: f64,
    /// This generation's share of all generations' events, in percent.
    pub percent: f64,
}

/// FlowJo's proliferation statistics, from the events of each generation.
///
/// With `N(i)` the events in generation `i` and each generation standing for
/// half as many original cells as the one before:
///
/// * cells at the start `S = Σ N(i) / 2^i`, over all generations;
/// * cells that went into division `D = Σ N(i) / 2^i` for `i ≥ 1`;
/// * total divisions `T = Σ i · N(i) / 2^i`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Indices {
    /// Average divisions of a cell of the original population, undivided
    /// cells included: `T / S`.
    pub division_index: f64,
    /// Average divisions of the cells that divided: `T / D`. `None` when no
    /// cell divided.
    pub proliferation_index: Option<f64>,
    /// Share of the original cells that divided, in percent (the precursor
    /// frequency): `100 · D / S`.
    pub percent_divided: f64,
    /// Fold expansion of the whole culture: all events over `S`.
    pub expansion_index: f64,
    /// Fold expansion of the cells that divided: divided events over `D`.
    /// `None` when no cell divided.
    pub replication_index: Option<f64>,
}

/// The sums [`Indices`] are made of, over the generations `i` with `N(i)`
/// events each.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Divisions {
    /// Cells at the start, `S = Σ N(i) / 2^i`.
    pub start: f64,
    /// Those of them that divided, `D`: the same sum without generation 0.
    pub divided_start: f64,
    /// Total divisions, `T = Σ i · N(i) / 2^i`.
    pub divisions: f64,
    /// All events now.
    pub total: f64,
    /// Events now in generation 1 and later.
    pub divided: f64,
}

impl Divisions {
    /// The sums over the events of each generation, generation 0 first.
    /// `None` when there are no events, or a count is negative or not finite.
    #[must_use]
    pub fn of(counts: &[f64]) -> Option<Self> {
        if counts.iter().any(|c| !c.is_finite() || *c < 0.0) {
            return None;
        }
        let mut sums = Self {
            start: 0.0,
            divided_start: 0.0,
            divisions: 0.0,
            total: 0.0,
            divided: 0.0,
        };
        let mut weight = 1.0;
        for (i, &n) in counts.iter().enumerate() {
            let original = n * weight;
            sums.start += original;
            sums.total += n;
            if i > 0 {
                sums.divided_start += original;
                sums.divided += n;
                sums.divisions += i as f64 * original;
            }
            weight *= 0.5;
        }
        (sums.start > 0.0).then_some(sums)
    }

    /// FlowJo's statistics from the sums.
    #[must_use]
    pub fn indices(&self) -> Indices {
        let responders = (self.divided_start > 0.0).then_some(self.divided_start);
        Indices {
            division_index: self.divisions / self.start,
            proliferation_index: responders.map(|d| self.divisions / d),
            percent_divided: 100.0 * self.divided_start / self.start,
            expansion_index: self.total / self.start,
            replication_index: responders.map(|d| self.divided / d),
        }
    }
}

/// FlowJo's proliferation statistics from the events of each generation,
/// generation 0 first. `None` when there are no events, or a count is
/// negative or not finite.
pub fn indices(counts: &[f64]) -> Option<Indices> {
    Divisions::of(counts).map(|sums| sums.indices())
}

/// A fitted proliferation model.
#[derive(Debug, Clone, PartialEq)]
pub struct Proliferation {
    /// Each generation, generation 0 first.
    pub generations: Vec<Generation>,
    /// The ratio of each peak's fluorescence to the one before.
    pub ratio: f64,
    /// The CV of every peak, in fluorescence.
    pub cv: f64,
    /// The standard deviation of every peak, in decades of log10
    /// fluorescence.
    pub sd: f64,
    /// FlowJo's statistics from the generations' counts.
    pub indices: Indices,
    /// Root mean square difference between the model and the histogram, in
    /// events per bin.
    pub rmsd: f64,
    /// Each generation's expected events in each bin of the histogram, to
    /// draw over it; one curve per generation, generation 0 first.
    pub curves: Vec<Vec<f64>>,
}

/// A fitted proliferation model with the working behind its numbers.
#[derive(Debug, Clone, PartialEq)]
pub struct ProliferationWork {
    /// The numbers.
    pub result: Proliferation,
    /// The sums behind the statistics.
    pub divisions: Divisions,
    /// (count - model)² ÷ count of each bin.
    pub terms: Vec<f64>,
    /// The sum of `terms`, which the fit makes as small as it can.
    pub sum: f64,
    /// The sum of (count - model)² over the bins.
    pub squares: f64,
    /// Generation 0's peak in fluorescence, or nothing when it is fixed.
    pub generation0: Option<Searched>,
    /// The peak ratio, or nothing when it is fixed.
    pub ratio: Option<Searched>,
    /// The CV of every peak, or nothing when it is fixed.
    pub cv: Option<Searched>,
    /// Each generation's peak, generation 0 first.
    pub peaks: Vec<PeakWork>,
}

/// The events of one generation's peak.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PeakWork {
    /// Events of the whole peak, on the histogram or not.
    pub events: f64,
    /// The part of the peak that is on the histogram, 0 to 1.
    pub inside: f64,
    /// The fit's sum with 1% fewer events in this peak.
    pub lower: f64,
    /// The fit's sum with 1% more.
    pub higher: f64,
}

/// Why a proliferation model could not be fitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProliferationError {
    /// The histogram holds no events.
    NoEvents,
    /// A fixed value is out of range, or fewer than one peak was asked for.
    InvalidSettings,
    /// No generation 0 peak was found and none was given.
    NoPeak,
    /// The fit did not converge on a valid model.
    FitFailed,
}

impl std::fmt::Display for ProliferationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NoEvents => "the histogram holds no events",
            Self::InvalidSettings => "a fixed ratio, CV, position or peak count is out of range",
            Self::NoPeak => "no undivided peak was found; set where generation 0 is",
            Self::FitFailed => "the model could not be fitted to this histogram",
        })
    }
}

impl std::error::Error for ProliferationError {}

/// The standard deviation in decades of a log-normal peak of CV `cv`.
fn sd_of_cv(cv: f64) -> f64 {
    (1.0 + cv * cv).ln().sqrt() / std::f64::consts::LN_10
}

/// The CV of a log-normal peak of `sd` decades.
fn cv_of_sd(sd: f64) -> f64 {
    ((sd * std::f64::consts::LN_10).powi(2).exp() - 1.0).sqrt()
}

/// Which of generation 0, ratio and CV the fitted vector holds.
struct Layout {
    fixed: [Option<f64>; 3],
}

impl Layout {
    fn encode(&self, full: [f64; 3]) -> Vec<f64> {
        (0..3)
            .filter(|&k| self.fixed[k].is_none())
            .map(|k| full[k])
            .collect()
    }

    /// Generation 0, ratio and CV from the fitted vector; `None` out of range.
    fn decode(&self, p: &[f64], lo: f64, hi: f64) -> Option<[f64; 3]> {
        let mut it = p.iter();
        let mut full = [0.0; 3];
        for (k, slot) in full.iter_mut().enumerate() {
            *slot = match self.fixed[k] {
                Some(v) => v,
                None => *it.next()?,
            };
        }
        let [g0, ratio, cv] = full;
        let ok = g0 >= lo
            && g0 <= hi
            && ratio >= RATIO_RANGE.0
            && ratio <= RATIO_RANGE.1
            && cv >= CV_RANGE.0
            && cv <= CV_RANGE.1;
        ok.then_some(full)
    }
}

/// Each generation's events per bin for unit count, `basis[g][bin]`.
fn basis(hist: &Histogram, g0: f64, ratio: f64, cv: f64, peaks: usize) -> Vec<Vec<f64>> {
    let sd = sd_of_cv(cv);
    let step = ratio.log10();
    (0..peaks)
        .map(|g| {
            let mu = g0 + g as f64 * step;
            (0..hist.counts().len())
                .map(|i| normal_mass(hist.edge(i), hist.edge(i + 1), mu, sd))
                .collect()
        })
        .collect()
}

/// Non-negative least squares on the normal equations (Lawson and Hanson):
/// minimizes `|A x - b|²` with `x ≥ 0`, given `ata = AᵀA` and `atb = Aᵀb`.
fn nnls(ata: &[f64], atb: &[f64], n: usize) -> Option<Vec<f64>> {
    let mut x = vec![0.0; n];
    let mut passive = vec![false; n];
    let scale = atb.iter().fold(0.0f64, |m, v| m.max(v.abs())).max(1e-300);
    let tol = 1e-10 * scale;
    let solve_passive = |passive: &[bool]| -> Option<Vec<f64>> {
        let idx: Vec<usize> = (0..n).filter(|&j| passive[j]).collect();
        let k = idx.len();
        let mut a = vec![0.0; k * k];
        let mut b = vec![0.0; k];
        for (r, &i) in idx.iter().enumerate() {
            b[r] = atb[i];
            for (c, &j) in idx.iter().enumerate() {
                a[r * k + c] = ata[i * n + j];
            }
        }
        if !solve(&mut a, &mut b, k) {
            return None;
        }
        let mut z = vec![0.0; n];
        for (r, &i) in idx.iter().enumerate() {
            z[i] = b[r];
        }
        Some(z)
    };
    for _ in 0..3 * n + 3 {
        let w: Vec<f64> = (0..n)
            .map(|i| atb[i] - (0..n).map(|j| ata[i * n + j] * x[j]).sum::<f64>())
            .collect();
        let Some(j) = (0..n)
            .filter(|&j| !passive[j] && w[j] > tol)
            .max_by(|&a, &b| w[a].total_cmp(&w[b]))
        else {
            break;
        };
        passive[j] = true;
        for _ in 0..3 * n + 3 {
            let z = solve_passive(&passive)?;
            if (0..n).all(|i| !passive[i] || z[i] > 0.0) {
                x = z;
                break;
            }
            let alpha = (0..n)
                .filter(|&i| passive[i] && z[i] <= 0.0)
                .map(|i| x[i] / (x[i] - z[i]))
                .fold(f64::INFINITY, f64::min);
            for i in 0..n {
                x[i] += alpha * (z[i] - x[i]);
                if passive[i] && x[i] <= 1e-12 * scale {
                    passive[i] = false;
                    x[i] = 0.0;
                }
            }
        }
    }
    Some(x)
}

/// Each generation's count for a peak layout, by weighted non-negative least
/// squares against the histogram.
fn amplitudes(counts: &[f64], basis: &[Vec<f64>]) -> Option<Vec<f64>> {
    let n = basis.len();
    let mut ata = vec![0.0; n * n];
    let mut atb = vec![0.0; n];
    for (bin, &y) in counts.iter().enumerate() {
        let w = 1.0 / y.max(1.0);
        for i in 0..n {
            let bi = basis[i][bin];
            if bi == 0.0 {
                continue;
            }
            atb[i] += w * bi * y;
            for j in 0..n {
                ata[i * n + j] += w * bi * basis[j][bin];
            }
        }
    }
    // A generation with no mass on the histogram gets a count of 0.
    for i in 0..n {
        if ata[i * n + i] < 1e-12 {
            for j in 0..n {
                ata[i * n + j] = 0.0;
                ata[j * n + i] = 0.0;
            }
            ata[i * n + i] = 1.0;
            atb[i] = 0.0;
        }
    }
    nnls(&ata, &atb, n)
}

/// Counts smoothed over five bins.
fn smooth(counts: &[f64]) -> Vec<f64> {
    (0..counts.len())
        .map(|i| {
            let a = i.saturating_sub(2);
            let b = (i + 3).min(counts.len());
            counts[a..b].iter().sum::<f64>() / (b - a) as f64
        })
        .collect()
}

/// Generation 0 and the CV to start from: the brightest local maximum of at
/// least a tenth of the tallest bin, and its half width.
fn starting_peak(hist: &Histogram) -> Option<(f64, f64)> {
    let s = smooth(hist.counts());
    let top = s.iter().copied().fold(0.0, f64::max);
    if top <= 0.0 {
        return None;
    }
    let n = s.len();
    let peak = (0..n)
        .rev()
        .find(|&i| s[i] >= 0.1 * top && (i == 0 || s[i] >= s[i - 1]) && (i + 1 == n || s[i] > s[i + 1]))?;
    let half = s[peak] / 2.0;
    let right = (peak..n).find(|&i| s[i] < half).unwrap_or(n - 1);
    // The right flank is clear of the other generations.
    let hwhm = (right - peak).max(1) as f64 * hist.bin_width();
    let sd = hwhm / 1.1774;
    Some((hist.center(peak), cv_of_sd(sd).clamp(CV_RANGE.0, CV_RANGE.1)))
}

/// Fits FlowJo's proliferation model to a histogram of log10 fluorescence.
pub fn fit(hist: &Histogram, settings: &Settings) -> Result<Proliferation, ProliferationError> {
    work(hist, settings).map(|work| work.result)
}

/// Fits the model and keeps the working behind its numbers.
pub fn work(hist: &Histogram, settings: &Settings) -> Result<ProliferationWork, ProliferationError> {
    if hist.total() <= 0.0 {
        return Err(ProliferationError::NoEvents);
    }
    let in_range = |v: Option<f64>, (a, b): (f64, f64)| v.is_none_or(|v| v.is_finite() && v >= a && v <= b);
    if !in_range(settings.ratio, RATIO_RANGE)
        || !in_range(settings.cv, CV_RANGE)
        || !in_range(settings.generation0, (hist.lo(), hist.hi()))
        || settings.peaks.is_some_and(|p| p == 0 || p > MAX_PEAKS)
    {
        return Err(ProliferationError::InvalidSettings);
    }

    let found = starting_peak(hist);
    let g0_start = match (settings.generation0, found) {
        (Some(g), _) => g,
        (None, Some((g, _))) => g,
        (None, None) => return Err(ProliferationError::NoPeak),
    };
    let cv_start = settings.cv.or(found.map(|f| f.1)).unwrap_or(0.3);
    let ratio_start = settings.ratio.unwrap_or(0.5);

    // Peaks: every generation whose center at the starting ratio is on the
    // histogram, plus one, so a dim last generation is not left out.
    let peaks = settings.peaks.unwrap_or_else(|| {
        let step = -ratio_start.log10();
        let on_scale = ((g0_start - hist.lo()) / step).floor().max(0.0) as usize + 1;
        (on_scale + 1).min(MAX_PEAKS)
    });

    let layout = Layout {
        fixed: [settings.generation0, settings.ratio, settings.cv],
    };
    let counts = hist.counts();
    let (lo, hi) = (hist.lo(), hist.hi());
    let distances = |a: &[f64], b: &[Vec<f64>], r: &mut Vec<f64>| {
        r.clear();
        r.extend(counts.iter().enumerate().map(|(bin, &y)| {
            let m: f64 = (0..peaks).map(|g| a[g] * b[g][bin]).sum();
            weighted(y, m)
        }));
    };
    let residuals = |full: [f64; 3], r: &mut Vec<f64>| -> bool {
        let b = basis(hist, full[0], full[1], full[2], peaks);
        let Some(a) = amplitudes(counts, &b) else {
            return false;
        };
        distances(&a, &b, r);
        true
    };

    let mut p = layout.encode([g0_start, ratio_start, cv_start]);
    if !p.is_empty() {
        levenberg_marquardt(
            &mut p,
            |p, r| match layout.decode(p, lo, hi) {
                Some(full) => residuals(full, r),
                None => false,
            },
            200,
        )
        .ok_or(ProliferationError::FitFailed)?;
    }
    let [g0, ratio, cv] = layout.decode(&p, lo, hi).ok_or(ProliferationError::FitFailed)?;

    let b = basis(hist, g0, ratio, cv, peaks);
    let a = amplitudes(counts, &b).ok_or(ProliferationError::FitFailed)?;
    let curves: Vec<Vec<f64>> = (0..peaks)
        .map(|g| b[g].iter().map(|v| v * a[g]).collect())
        .collect();
    let gen_counts: Vec<f64> = curves.iter().map(|c| c.iter().sum()).collect();
    let all: f64 = gen_counts.iter().sum();
    let divisions = Divisions::of(&gen_counts).ok_or(ProliferationError::FitFailed)?;
    let step = ratio.log10();
    let generations = gen_counts
        .iter()
        .enumerate()
        .map(|(g, &count)| {
            let log_mean = g0 + g as f64 * step;
            Generation {
                index: g,
                log_mean,
                mean: 10f64.powf(log_mean),
                count,
                percent: 100.0 * count / all,
            }
        })
        .collect();
    let squares = counts
        .iter()
        .enumerate()
        .map(|(bin, &y)| {
            let d = y - curves.iter().map(|c| c[bin]).sum::<f64>();
            d * d
        })
        .sum::<f64>();
    let rmsd = (squares / counts.len() as f64).sqrt();

    // What the sum becomes when one number moves and the others stay.
    let mut r = Vec::with_capacity(counts.len());
    distances(&a, &b, &mut r);
    let terms: Vec<f64> = r.iter().map(|d| d * d).collect();
    let sum_of = |a: &[f64], b: &[Vec<f64>]| -> f64 {
        let mut r = Vec::with_capacity(counts.len());
        distances(a, b, &mut r);
        r.iter().map(|d| d * d).sum()
    };
    let sum_at = |full: [f64; 3]| Some(sum_of(&a, &basis(hist, full[0], full[1], full[2], peaks)));
    let peak_work = (0..peaks)
        .map(|g| {
            let moved = |factor: f64| {
                let mut other = a.clone();
                other[g] *= factor;
                sum_of(&other, &b)
            };
            PeakWork {
                events: a[g],
                inside: b[g].iter().sum(),
                lower: moved(0.99),
                higher: moved(1.01),
            }
        })
        .collect();
    let free = |k: usize| layout.fixed[k].is_none();
    let generation0 = free(0).then(|| {
        Searched::new(10f64.powf(g0_start), 10f64.powf(g0), |moved| {
            sum_at([moved.log10(), ratio, cv])
        })
    });
    let ratio_found = free(1).then(|| Searched::new(ratio_start, ratio, |moved| sum_at([g0, moved, cv])));
    let cv_found = free(2).then(|| Searched::new(cv_start, cv, |moved| sum_at([g0, ratio, moved])));

    let result = Proliferation {
        generations,
        ratio,
        cv,
        sd: sd_of_cv(cv),
        indices: divisions.indices(),
        rmsd,
        curves,
    };
    Ok(ProliferationWork {
        result,
        divisions,
        sum: terms.iter().sum(),
        terms,
        squares,
        generation0,
        ratio: ratio_found,
        cv: cv_found,
        peaks: peak_work,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nnls_keeps_counts_non_negative() {
        // Columns e1 and e1+e2, target (1, -1): unconstrained x = (2, -1).
        let ata = [1.0, 1.0, 1.0, 2.0];
        let atb = [1.0, 0.0];
        let x = nnls(&ata, &atb, 2).expect("valid");
        assert!(x.iter().all(|v| *v >= 0.0));
        assert!((x[0] - 1.0).abs() < 1e-9 && x[1].abs() < 1e-12);
    }

    #[test]
    fn cv_and_sd_round_trip() {
        for cv in [0.05, 0.3, 1.0] {
            assert!((cv_of_sd(sd_of_cv(cv)) - cv).abs() < 1e-12);
        }
    }
}
