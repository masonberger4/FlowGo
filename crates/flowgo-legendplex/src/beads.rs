//! Finding the beads: Beads A and B on scatter, then each bead ID on the classification channel.

use serde::{Deserialize, Serialize};

use crate::analysis::{BeadSet, BeadStat};
use crate::num::{kmeans_1d, mad_sd, median};

/// One sample's events, a column per channel, in the FCS file's (linear) scale.
#[derive(Debug, Clone, Copy)]
pub struct BeadEvents<'a> {
    /// Forward scatter.
    pub fsc: &'a [f64],
    /// Side scatter.
    pub ssc: &'a [f64],
    /// Classification channel (APC on most cytometers).
    pub classification: &'a [f64],
    /// Reporter channel (PE).
    pub reporter: &'a [f64],
}

/// Where the gates fell, for drawing them. Scatter values are log10; classification bounds too.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BeadGates {
    /// Center (log10 FSC, log10 SSC) and robust sd per axis of Beads A, then of Beads B.
    pub scatter: Vec<(BeadSet, [f64; 2], [f64; 2])>,
    /// (set, bead ID, low, high) in log10 classification.
    pub ids: Vec<(BeadSet, u32, f64, f64)>,
}

/// The result of [`identify_beads`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Identified {
    /// Per bead (set, ID): the reporter values of its events.
    pub beads: Vec<(BeadSet, u32, Vec<f64>)>,
    /// Where the gates fell.
    pub gates: BeadGates,
    /// Events in neither scatter gate or outside every bead ID gate.
    pub unassigned: usize,
}

/// Median reporter MFI and count of one bead population. BioLegend's software reports the
/// median PE (its manual, 02-0022-02).
pub fn bead_stat(reporter: &[f64]) -> BeadStat {
    BeadStat {
        mfi: median(reporter).unwrap_or(f64::NAN),
        count: reporter.len(),
    }
}

/// How many robust sd from its center a bead gate reaches.
pub const SD_LIMIT: f64 = 3.5;
const BINS: usize = 64;

fn log(v: f64) -> f64 {
    v.max(1.0).log10()
}

fn quantile(v: &[f64], q: f64) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    s[((s.len() - 1) as f64 * q).round() as usize]
}

/// The two densest separated peaks of the log-scatter plot, lowest FSC first.
fn scatter_peaks(lf: &[f64], ls: &[f64]) -> Option<[[f64; 2]; 2]> {
    let (f0, f1) = (quantile(lf, 0.005), quantile(lf, 0.995));
    let (s0, s1) = (quantile(ls, 0.005), quantile(ls, 0.995));
    if f1 <= f0 || s1 <= s0 {
        return None;
    }
    let bin = |v: f64, lo: f64, hi: f64| {
        (((v - lo) / (hi - lo) * BINS as f64) as isize).clamp(0, BINS as isize - 1) as usize
    };
    let mut h = vec![0.0f64; BINS * BINS];
    for (f, s) in lf.iter().zip(ls) {
        h[bin(*f, f0, f1) * BINS + bin(*s, s0, s1)] += 1.0;
    }
    for _ in 0..2 {
        let mut g = vec![0.0; BINS * BINS];
        for i in 0..BINS {
            for j in 0..BINS {
                let mut s = 0.0;
                for di in -1isize..=1 {
                    for dj in -1isize..=1 {
                        let (a, b) = (i as isize + di, j as isize + dj);
                        if a >= 0 && b >= 0 && (a as usize) < BINS && (b as usize) < BINS {
                            s += h[a as usize * BINS + b as usize];
                        }
                    }
                }
                g[i * BINS + j] = s / 9.0;
            }
        }
        h = g;
    }
    let mut maxima: Vec<(f64, usize, usize)> = Vec::new();
    for i in 0..BINS {
        for j in 0..BINS {
            let v = h[i * BINS + j];
            if v <= 0.0 {
                continue;
            }
            let mut top = true;
            for di in -1isize..=1 {
                for dj in -1isize..=1 {
                    let (a, b) = (i as isize + di, j as isize + dj);
                    if (di, dj) != (0, 0)
                        && a >= 0
                        && b >= 0
                        && (a as usize) < BINS
                        && (b as usize) < BINS
                        && h[a as usize * BINS + b as usize] > v
                    {
                        top = false;
                    }
                }
            }
            if top {
                maxima.push((v, i, j));
            }
        }
    }
    maxima.sort_by(|a, b| b.0.total_cmp(&a.0));
    let first = *maxima.first()?;
    let second = *maxima.iter().skip(1).find(|m| {
        let (di, dj) = (m.1 as f64 - first.1 as f64, m.2 as f64 - first.2 as f64);
        (di * di + dj * dj).sqrt() >= 4.0
    })?;
    let center = |m: (f64, usize, usize)| {
        [
            f0 + (m.1 as f64 + 0.5) / BINS as f64 * (f1 - f0),
            s0 + (m.2 as f64 + 0.5) / BINS as f64 * (s1 - s0),
        ]
    };
    let (p, q) = (center(first), center(second));
    Some(if p[0] <= q[0] { [p, q] } else { [q, p] })
}

/// Sorts events into bead populations with given gates, as edited by hand or stamped from
/// another well: an event belongs to the bead set whose scatter gate (within 3.5 robust sd of its
/// center, on log scatter) it is closest to, then to the first bead ID of that set whose interval
/// on the log classification channel holds it. Bead IDs of the panel that the gates lack get no
/// events.
pub fn apply_gates(events: BeadEvents<'_>, gates: &BeadGates, panel: &[(BeadSet, u32)]) -> Identified {
    let n = events
        .fsc
        .len()
        .min(events.ssc.len())
        .min(events.classification.len())
        .min(events.reporter.len());
    let mut beads: Vec<(BeadSet, u32, Vec<f64>)> = Vec::new();
    for (set, id) in panel {
        if !beads.iter().any(|b| b.0 == *set && b.1 == *id) {
            beads.push((*set, *id, Vec::new()));
        }
    }
    beads.sort_by_key(|b| (b.0, b.1));
    let mut assigned = 0usize;
    for i in 0..n {
        let (lf, ls) = (log(events.fsc[i]), log(events.ssc[i]));
        let mut best: Option<(BeadSet, f64)> = None;
        for (set, c, s) in &gates.scatter {
            let z = ((lf - c[0]) / s[0].max(1e-6)).powi(2) + ((ls - c[1]) / s[1].max(1e-6)).powi(2);
            if z <= SD_LIMIT * SD_LIMIT && best.is_none_or(|b| z < b.1) {
                best = Some((*set, z));
            }
        }
        let Some((set, _)) = best else { continue };
        let lc = log(events.classification[i]);
        let Some((_, id, _, _)) = gates
            .ids
            .iter()
            .find(|(s, _, lo, hi)| *s == set && lc >= *lo && lc <= *hi)
        else {
            continue;
        };
        if let Some(b) = beads.iter_mut().find(|b| b.0 == set && b.1 == *id) {
            b.2.push(events.reporter[i]);
            assigned += 1;
        }
    }
    Identified {
        beads,
        gates: gates.clone(),
        unassigned: n - assigned,
    }
}

/// Gates Beads A (smaller) and B (larger) on log scatter, then splits each set into as many
/// bead IDs as the panel lists for it, by k-means on log10 classification intensity: the
/// dimmest population gets the lowest ID number (A4 below A5 and so on). That order is FlowGo's
/// reading of the kit's bead layout and needs checking on real LEGENDplex files. Each
/// population keeps the events within 3.5 robust sd of its center. `panel` lists the bead
/// IDs in use per set; a set with none is skipped.
pub fn identify_beads(events: BeadEvents<'_>, panel: &[(BeadSet, u32)]) -> Option<Identified> {
    let n = events
        .fsc
        .len()
        .min(events.ssc.len())
        .min(events.classification.len())
        .min(events.reporter.len());
    if n < 10 {
        return None;
    }
    let lf: Vec<f64> = events.fsc[..n].iter().map(|v| log(*v)).collect();
    let ls: Vec<f64> = events.ssc[..n].iter().map(|v| log(*v)).collect();
    let peaks = scatter_peaks(&lf, &ls)?;

    // First pass: nearest peak. Then robust center and spread per set, and the final gate.
    let near: Vec<usize> = (0..n)
        .map(|i| {
            let d = |p: [f64; 2]| (lf[i] - p[0]).powi(2) + (ls[i] - p[1]).powi(2);
            usize::from(d(peaks[1]) < d(peaks[0]))
        })
        .collect();
    let mut stats = Vec::new();
    for (k, peak) in peaks.iter().enumerate() {
        // Seed each set from events near its peak, to keep debris out of the spread.
        let sep = ((peaks[1][0] - peaks[0][0]).powi(2) + (peaks[1][1] - peaks[0][1]).powi(2)).sqrt();
        let idx: Vec<usize> = (0..n)
            .filter(|&i| {
                near[i] == k && ((lf[i] - peak[0]).powi(2) + (ls[i] - peak[1]).powi(2)).sqrt() < sep / 2.0
            })
            .collect();
        let xs: Vec<f64> = idx.iter().map(|&i| lf[i]).collect();
        let ys: Vec<f64> = idx.iter().map(|&i| ls[i]).collect();
        let (mx, my) = (median(&xs)?, median(&ys)?);
        let (sx, sy) = (mad_sd(&xs, mx).max(1e-3), mad_sd(&ys, my).max(1e-3));
        stats.push(([mx, my], [sx, sy]));
    }
    let mut set_of = vec![None; n];
    for i in 0..n {
        let mut best: Option<(usize, f64)> = None;
        for (k, (c, s)) in stats.iter().enumerate() {
            let z = ((lf[i] - c[0]) / s[0]).powi(2) + ((ls[i] - c[1]) / s[1]).powi(2);
            if z <= SD_LIMIT * SD_LIMIT && best.is_none_or(|b| z < b.1) {
                best = Some((k, z));
            }
        }
        set_of[i] = best.map(|b| b.0);
    }

    let sets = [BeadSet::A, BeadSet::B];
    let mut gates = BeadGates {
        scatter: Vec::new(),
        ids: Vec::new(),
    };
    let mut beads = Vec::new();
    let mut assigned = 0usize;
    for (k, set) in sets.iter().enumerate() {
        gates.scatter.push((*set, stats[k].0, stats[k].1));
        let mut ids: Vec<u32> = panel
            .iter()
            .filter(|(s, _)| s == set)
            .map(|(_, id)| *id)
            .collect();
        ids.sort_unstable();
        ids.dedup();
        if ids.is_empty() {
            continue;
        }
        let members: Vec<usize> = (0..n).filter(|&i| set_of[i] == Some(k)).collect();
        let lc: Vec<f64> = members.iter().map(|&i| log(events.classification[i])).collect();
        let (_, labels) = kmeans_1d(&lc, ids.len());
        for (c, id) in ids.iter().enumerate() {
            let vals: Vec<f64> = lc
                .iter()
                .zip(&labels)
                .filter(|(_, l)| **l == c)
                .map(|(v, _)| *v)
                .collect();
            let Some(m) = median(&vals) else {
                gates.ids.push((*set, *id, f64::NAN, f64::NAN));
                beads.push((*set, *id, Vec::new()));
                continue;
            };
            let s = mad_sd(&vals, m).max(1e-3);
            let (lo, hi) = (m - SD_LIMIT * s, m + SD_LIMIT * s);
            let reporter: Vec<f64> = members
                .iter()
                .zip(&lc)
                .zip(&labels)
                .filter(|((_, v), l)| **l == c && **v >= lo && **v <= hi)
                .map(|((&i, _), _)| events.reporter[i])
                .collect();
            assigned += reporter.len();
            gates.ids.push((*set, *id, lo, hi));
            beads.push((*set, *id, reporter));
        }
    }
    Some(Identified {
        beads,
        gates,
        unassigned: n - assigned,
    })
}
