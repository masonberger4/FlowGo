//! Cell cycle: the share of a population in G0/G1, S and G2/M, fitted to a
//! histogram of DNA content on a linear axis, like FlowJo's Cell Cycle
//! platform.
//!
//! Two models, as in FlowJo:
//!
//! * **Watson (pragmatic)**: a normal curve is fitted to the leading edge of
//!   the G1 peak and another to the trailing edge of the G2 peak, where S
//!   phase cells hardly reach, and S phase is what is left between the two
//!   peaks once both curves are taken away.
//!   S phase cells that lie under a peak are counted with that peak, so
//!   Watson reads S lower than Dean-Jett-Fox when S reaches into the peaks.
//! * **Dean-Jett-Fox**: the two normal curves and an S phase are fitted to the
//!   whole histogram at once. S phase is a second-order polynomial between the
//!   two peak means, each part of it broadened by a normal curve whose width
//!   goes from the G1 width to the G2 width.
//!
//! Both take FlowJo's constraints: where to look for each peak, the G2 peak
//! as a fixed multiple of the G1 peak, and the same CV for both peaks.
//!
//! Not yet checked against FlowJo: none of Mase's workspaces holds a cell
//! cycle analysis, so FlowGo's numbers are checked against histograms built
//! from known shares (tests/cell_cycle.rs). The defaults FlowGo assumes are on
//! [`Settings`]. Counts are fitted with Poisson weights (each bin's residual
//! divided by the square root of its count), which FlowJo's documentation does
//! not state.

use crate::Histogram;
use crate::fit::{Searched, levenberg_marquardt, normal_mass, weighted};

/// Which model splits the histogram into phases.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Model {
    /// Watson (pragmatic), FlowJo's default.
    #[default]
    Watson,
    /// Dean-Jett-Fox.
    DeanJettFox,
}

/// How a cell cycle model is fitted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// The model.
    pub model: Model,
    /// Where on the axis to look for the G1 peak. `None`: the highest point
    /// of the histogram above its lowest twentieth, where debris piles up.
    pub g1_range: Option<(f64, f64)>,
    /// Where on the axis to look for the G2 peak. `None`: the highest point
    /// between 1.75 and 2.25 times the G1 peak.
    pub g2_range: Option<(f64, f64)>,
    /// Fix the G2 peak mean at this multiple of the G1 peak mean (FlowJo's
    /// "G2 peak = G1 × ..."). `None`: fitted freely.
    pub g2_g1_ratio: Option<f64>,
    /// Make both peaks the same CV (FlowJo's "constrain CV G1 = G2").
    pub equal_cv: bool,
}

impl Default for Settings {
    /// Watson with no constraints. FlowJo's own defaults are not checked.
    fn default() -> Self {
        Self {
            model: Model::Watson,
            g1_range: None,
            g2_range: None,
            g2_g1_ratio: None,
            equal_cv: false,
        }
    }
}

/// One fitted peak.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Peak {
    /// Its mean, in axis units.
    pub mean: f64,
    /// Its standard deviation, in axis units.
    pub sd: f64,
    /// Its CV, in percent.
    pub cv: f64,
    /// Its events.
    pub count: f64,
    /// Its share of the modelled events, in percent.
    pub percent: f64,
}

/// Each phase's expected events in each bin of the histogram that was fitted,
/// to draw over it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Curves {
    /// G0/G1.
    pub g1: Vec<f64>,
    /// S.
    pub s: Vec<f64>,
    /// G2/M.
    pub g2: Vec<f64>,
}

/// A fitted cell cycle.
#[derive(Debug, Clone, PartialEq)]
pub struct CellCycle {
    /// The model that was fitted.
    pub model: Model,
    /// The G0/G1 peak.
    pub g1: Peak,
    /// The G2/M peak.
    pub g2: Peak,
    /// Events in S phase.
    pub s_count: f64,
    /// S phase share of the modelled events, in percent.
    pub s_percent: f64,
    /// The G2 mean over the G1 mean.
    pub g2_g1_ratio: f64,
    /// Root mean square of observed minus modelled counts over the bins that
    /// were fitted.
    pub rmsd: f64,
    /// The part of the axis that was modelled; debris below it and aggregates
    /// above it are left out of the shares.
    pub fit_range: (f64, f64),
    /// The curves of each phase.
    pub curves: Curves,
}

/// A fitted cell cycle with the working behind its numbers.
#[derive(Debug, Clone, PartialEq)]
pub struct CycleWork {
    /// The numbers.
    pub result: CellCycle,
    /// Events of all three phases, which the shares are of.
    pub total: f64,
    /// The bins the numbers were fitted to: those of `modelled`, or for
    /// Watson only those outside `edges`.
    pub fitted: Vec<usize>,
    /// (count - model)² ÷ count of each bin in `fitted`, where the model is
    /// the two peaks, with S phase for Dean-Jett-Fox.
    pub terms: Vec<f64>,
    /// The sum of `terms`, which the fit makes as small as it can.
    pub sum: f64,
    /// Watson fits the bins up to the first value and from the second one.
    pub edges: Option<(f64, f64)>,
    /// The bins of the part of the axis that was modelled.
    pub modelled: Vec<usize>,
    /// The sum of (count - model)² over `modelled`, S phase included.
    pub squares: f64,
    /// Events of G1.
    pub g1_count: Searched,
    /// The mean of G1.
    pub g1_mean: Searched,
    /// The standard deviation of G1.
    pub g1_sd: Searched,
    /// Events of G2.
    pub g2_count: Searched,
    /// The mean of G2, or nothing when it is a fixed multiple of G1's.
    pub g2_mean: Option<Searched>,
    /// The standard deviation of G2, or nothing when its CV is that of G1.
    pub g2_sd: Option<Searched>,
    /// The three numbers of Dean-Jett-Fox's S phase, `c0 + c1 u + c2 u²`
    /// events for each unit of u, which goes from 0 at the G1 mean to 1 at
    /// the G2 mean.
    pub s_numbers: Option<[Searched; 3]>,
    /// Dean-Jett-Fox's S phase in the slices it is added up from.
    pub s_slices: Vec<SSlice>,
}

/// One slice of Dean-Jett-Fox's S phase.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SSlice {
    /// The middle of the slice, from 0 at the G1 mean to 1 at the G2 mean.
    pub u: f64,
    /// `c0 + c1 u + c2 u²`, or 0 where that is negative.
    pub density: f64,
    /// Its events.
    pub events: f64,
}

/// Why a cell cycle could not be fitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellCycleError {
    /// The histogram holds no events.
    NoEvents,
    /// No G1 peak where one was looked for.
    NoG1Peak,
    /// Where the G2 peak would be is off the histogram.
    NoG2Window,
    /// The fit did not converge on a valid model.
    FitFailed,
}

impl std::fmt::Display for CellCycleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NoEvents => "the histogram holds no events",
            Self::NoG1Peak => "no G1 peak was found where it was looked for",
            Self::NoG2Window => "the G2 peak would be off the scale of the histogram",
            Self::FitFailed => "the model could not be fitted to this histogram",
        })
    }
}

impl std::error::Error for CellCycleError {}

/// Sub-steps of the S phase integral between the two peak means.
const S_STEPS: usize = 48;

/// The parameters of a model, decoded from the fitted vector.
#[derive(Debug, Clone, Copy)]
struct Components {
    a1: f64,
    mu1: f64,
    s1: f64,
    a2: f64,
    mu2: f64,
    s2: f64,
    /// S phase polynomial in u = (t - mu1) / (mu2 - mu1), counts per unit u.
    c: [f64; 3],
}

impl Components {
    fn s_density(&self, u: f64) -> f64 {
        (self.c[0] + self.c[1] * u + self.c[2] * u * u).max(0.0)
    }

    /// Events of S phase in `[a, b)`.
    fn s_mass(&self, a: f64, b: f64) -> f64 {
        let du = 1.0 / S_STEPS as f64;
        (0..S_STEPS)
            .map(|k| {
                let u = (k as f64 + 0.5) * du;
                let t = self.mu1 + u * (self.mu2 - self.mu1);
                let sd = self.s1 + u * (self.s2 - self.s1);
                self.s_density(u) * du * normal_mass(a, b, t, sd)
            })
            .sum()
    }

    fn s_slices(&self) -> Vec<SSlice> {
        let du = 1.0 / S_STEPS as f64;
        (0..S_STEPS)
            .map(|k| {
                let u = (k as f64 + 0.5) * du;
                let density = self.s_density(u);
                SSlice {
                    u,
                    density,
                    events: density * du,
                }
            })
            .collect()
    }
}

/// How the fitted vector maps to [`Components`] under the settings.
struct Layout {
    ratio: Option<f64>,
    equal_cv: bool,
    with_s: bool,
}

impl Layout {
    fn encode(&self, c: &Components) -> Vec<f64> {
        let mut p = vec![c.a1.ln(), c.mu1, c.s1.ln(), c.a2.max(1e-3).ln()];
        if self.ratio.is_none() {
            p.push(c.mu2);
        }
        if !self.equal_cv {
            p.push(c.s2.ln());
        }
        if self.with_s {
            p.extend_from_slice(&c.c);
        }
        p
    }

    fn decode(&self, p: &[f64]) -> Option<Components> {
        let mut it = p.iter().copied();
        let a1 = it.next()?.exp();
        let mu1 = it.next()?;
        let s1 = it.next()?.exp();
        let a2 = it.next()?.exp();
        // The settings give what the vector leaves out.
        let mu2 = if self.ratio.is_none() { it.next()? } else { mu1 };
        let s2 = if self.equal_cv { s1 } else { it.next()?.exp() };
        let c = if self.with_s {
            [it.next()?, it.next()?, it.next()?]
        } else {
            [0.0; 3]
        };
        self.held(Components {
            a1,
            mu1,
            s1,
            a2,
            mu2,
            s2,
            c,
        })
    }

    /// The model with what the settings fix put in place, or nothing when it
    /// is not a valid one.
    fn held(&self, mut c: Components) -> Option<Components> {
        if let Some(ratio) = self.ratio {
            c.mu2 = ratio * c.mu1;
        }
        if self.equal_cv {
            c.s2 = c.s1 * c.mu2 / c.mu1;
        }
        let ok = [c.a1, c.mu1, c.s1, c.a2, c.mu2, c.s2]
            .iter()
            .all(|x| x.is_finite())
            && c.mu1 > 0.0
            && c.mu2 > c.mu1
            && c.s1 > 0.0
            && c.s2 > 0.0;
        ok.then_some(c)
    }
}

/// Fits a cell cycle model to a histogram of DNA content.
pub fn fit(hist: &Histogram, settings: &Settings) -> Result<CellCycle, CellCycleError> {
    work(hist, settings).map(|work| work.result)
}

/// Fits a cell cycle model and keeps the working behind its numbers.
pub fn work(hist: &Histogram, settings: &Settings) -> Result<CycleWork, CellCycleError> {
    let counts = hist.counts();
    if hist.total() <= 0.0 {
        return Err(CellCycleError::NoEvents);
    }
    let n = counts.len();
    let w = hist.bin_width();
    let smooth = smoothed(counts);

    // G1: the highest point where it is looked for.
    let (g1_lo, g1_hi) = match settings.g1_range {
        Some((a, b)) => (hist.bin_of(a.min(b)), hist.bin_of(a.max(b))),
        None => (n / 20, n - 1),
    };
    let p1 = highest(&smooth, g1_lo, g1_hi).ok_or(CellCycleError::NoG1Peak)?;
    let mu1 = hist.center(p1);
    let s1 = half_width_left(&smooth, p1).max(1.0) * w / 1.1774;

    // G2: fixed by the ratio, or the highest point of its window.
    let mu2 = match (settings.g2_g1_ratio, settings.g2_range) {
        (Some(r), _) if r > 1.0 => r * mu1,
        (Some(_), _) => return Err(CellCycleError::NoG2Window),
        (None, range) => {
            let (a, b) = range
                .map(|(a, b)| (a.min(b), a.max(b)))
                .unwrap_or((1.75 * mu1, 2.25 * mu1));
            if a >= hist.hi() || b <= mu1 {
                return Err(CellCycleError::NoG2Window);
            }
            let lo = hist.bin_of(a.max(mu1 + 2.0 * s1)).max(p1 + 1);
            let p2 = highest(&smooth, lo, hist.bin_of(b)).ok_or(CellCycleError::NoG2Window)?;
            hist.center(p2)
        }
    };
    if mu2 >= hist.hi() {
        return Err(CellCycleError::NoG2Window);
    }
    let s2 = s1 * mu2 / mu1;
    let height = |x: f64| smooth[hist.bin_of(x)];
    let gauss_area = |h: f64, sd: f64| (h * sd * (2.0 * std::f64::consts::PI).sqrt() / w).max(1.0);

    // S phase: the mean count between the two peaks.
    let inner: Vec<f64> = (0..n)
        .filter(|&i| {
            let x = hist.center(i);
            x > mu1 + 2.0 * s1 && x < mu2 - 2.0 * s2
        })
        .map(|i| counts[i])
        .collect();
    let s_level = if inner.is_empty() {
        0.0
    } else {
        inner.iter().sum::<f64>() / inner.len() as f64
    };
    let init = Components {
        a1: gauss_area(height(mu1), s1),
        mu1,
        s1,
        a2: gauss_area((height(mu2) - s_level).max(0.0), s2),
        mu2,
        s2,
        c: [s_level * (mu2 - mu1) / w, 0.0, 0.0],
    };

    // The modelled part of the axis: four widths beyond each peak.
    let fit_lo = (mu1 - 4.0 * s1).max(hist.lo());
    let fit_hi = (mu2 + 4.0 * s2).min(hist.hi());
    let bins: Vec<usize> = (0..n)
        .filter(|&i| hist.center(i) >= fit_lo && hist.center(i) < fit_hi)
        .collect();

    let layout = Layout {
        ratio: settings.g2_g1_ratio,
        equal_cv: settings.equal_cv,
        with_s: settings.model == Model::DeanJettFox,
    };
    // Watson fits the two peaks on their outer edges only.
    let edges = match settings.model {
        Model::DeanJettFox => None,
        Model::Watson => Some((mu1 + 0.5 * s1, mu2 - 0.5 * s2)),
    };
    let fitted: Vec<usize> = bins
        .iter()
        .copied()
        .filter(|&i| {
            let x = hist.center(i);
            edges.is_none_or(|(low, high)| x <= low || x >= high)
        })
        .collect();
    if fitted.len() < 8 {
        return Err(CellCycleError::FitFailed);
    }

    let model_at = |c: &Components, i: usize| {
        let (a, b) = (hist.edge(i), hist.edge(i + 1));
        let mut y = c.a1 * normal_mass(a, b, c.mu1, c.s1) + c.a2 * normal_mass(a, b, c.mu2, c.s2);
        if layout.with_s {
            y += c.s_mass(a, b);
        }
        y
    };
    let mut p = layout.encode(&init);
    levenberg_marquardt(
        &mut p,
        |p, r| {
            let Some(c) = layout.decode(p) else {
                return false;
            };
            r.clear();
            r.extend(fitted.iter().map(|&i| weighted(counts[i], model_at(&c, i))));
            true
        },
        200,
    )
    .ok_or(CellCycleError::FitFailed)?;
    let c = layout.decode(&p).ok_or(CellCycleError::FitFailed)?;

    // Curves over every bin, and S phase for Watson from what is left.
    let mut curves = Curves {
        g1: vec![0.0; n],
        s: vec![0.0; n],
        g2: vec![0.0; n],
    };
    for (i, &observed) in counts.iter().enumerate() {
        let (a, b) = (hist.edge(i), hist.edge(i + 1));
        curves.g1[i] = c.a1 * normal_mass(a, b, c.mu1, c.s1);
        curves.g2[i] = c.a2 * normal_mass(a, b, c.mu2, c.s2);
        curves.s[i] = match settings.model {
            Model::DeanJettFox => c.s_mass(a, b),
            Model::Watson => {
                let x = hist.center(i);
                if x > c.mu1 && x < c.mu2 {
                    (observed - curves.g1[i] - curves.g2[i]).max(0.0)
                } else {
                    0.0
                }
            }
        };
    }
    let s_slices = match settings.model {
        Model::DeanJettFox => c.s_slices(),
        Model::Watson => Vec::new(),
    };
    let s_count: f64 = match settings.model {
        Model::DeanJettFox => s_slices.iter().map(|slice| slice.events).sum(),
        Model::Watson => curves.s.iter().sum(),
    };
    let squares = bins
        .iter()
        .map(|&i| {
            let d = counts[i] - curves.g1[i] - curves.g2[i] - curves.s[i];
            d * d
        })
        .sum::<f64>();
    let rmsd = (squares / bins.len() as f64).sqrt();

    let total = c.a1 + c.a2 + s_count;
    if total.is_nan() || total <= 0.0 {
        return Err(CellCycleError::FitFailed);
    }
    let peak = |count: f64, mean: f64, sd: f64| Peak {
        mean,
        sd,
        cv: 100.0 * sd / mean,
        count,
        percent: 100.0 * count / total,
    };
    let terms_of = |c: &Components| -> Vec<f64> {
        fitted
            .iter()
            .map(|&i| weighted(counts[i], model_at(c, i)).powi(2))
            .collect()
    };
    let terms = terms_of(&c);
    // What the sum becomes when one number moves and the others stay.
    let searched = |start: f64, value: f64, put: fn(&mut Components, f64)| {
        Searched::new(start, value, |moved| {
            let mut other = c;
            put(&mut other, moved);
            Some(terms_of(&layout.held(other)?).iter().sum())
        })
    };
    let result = CellCycle {
        model: settings.model,
        g1: peak(c.a1, c.mu1, c.s1),
        g2: peak(c.a2, c.mu2, c.s2),
        s_count,
        s_percent: 100.0 * s_count / total,
        g2_g1_ratio: c.mu2 / c.mu1,
        rmsd,
        fit_range: (fit_lo, fit_hi),
        curves,
    };
    Ok(CycleWork {
        total,
        sum: terms.iter().sum(),
        terms,
        edges,
        squares,
        g1_count: searched(init.a1, c.a1, |c, v| c.a1 = v),
        g1_mean: searched(init.mu1, c.mu1, |c, v| c.mu1 = v),
        g1_sd: searched(init.s1, c.s1, |c, v| c.s1 = v),
        g2_count: searched(init.a2, c.a2, |c, v| c.a2 = v),
        g2_mean: (layout.ratio.is_none()).then(|| searched(init.mu2, c.mu2, |c, v| c.mu2 = v)),
        g2_sd: (!layout.equal_cv).then(|| searched(init.s2, c.s2, |c, v| c.s2 = v)),
        s_numbers: layout.with_s.then(|| {
            [
                searched(init.c[0], c.c[0], |c, v| c.c[0] = v),
                searched(init.c[1], c.c[1], |c, v| c.c[1] = v),
                searched(init.c[2], c.c[2], |c, v| c.c[2] = v),
            ]
        }),
        s_slices,
        fitted,
        modelled: bins,
        result,
    })
}

/// A five-bin moving average, to find peaks without chasing noise.
fn smoothed(counts: &[f64]) -> Vec<f64> {
    let n = counts.len();
    (0..n)
        .map(|i| {
            let a = i.saturating_sub(2);
            let b = (i + 3).min(n);
            counts[a..b].iter().sum::<f64>() / (b - a) as f64
        })
        .collect()
}

/// The highest bin in `[lo, hi]`, if it holds anything.
fn highest(v: &[f64], lo: usize, hi: usize) -> Option<usize> {
    let hi = hi.min(v.len().checked_sub(1)?);
    (lo..=hi)
        .max_by(|&a, &b| v[a].total_cmp(&v[b]))
        .filter(|&i| v[i] > 0.0)
}

/// Bins from the peak down to half its height on the left side.
fn half_width_left(v: &[f64], peak: usize) -> f64 {
    let half = v[peak] / 2.0;
    let mut i = peak;
    while i > 0 && v[i] > half {
        i -= 1;
    }
    (peak - i) as f64
}
