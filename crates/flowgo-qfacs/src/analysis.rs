//! From a setup and measured gMFIs to antibodies bound and antigens per cell.
//!
//! 1. A bead curve per bead run.
//! 2. Per well: gMFI → PE per cell; ABC = (PE − same-row no-antibody PE) / F:P.
//! 3. Every antibody is fitted with both models, each reported as its own row: Isotype (the
//!    matched isotype's ABC at the same concentration subtracted, by log-concentration
//!    interpolation, then a one-site fit) and NS (no subtraction; total-binding fit). The two are
//!    never combined.
//! 4. Antigens per cell = Bmax × valency.
//!
//! QC conditions become flags; nothing is excluded.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

use crate::calc::{BeadCurve, FitResult, Model, fit_beads, ns_fit, one_site_fit};
use crate::num::fmt_g;
use crate::setup::{Issue, Level, Reagent, Role, Setup, Well, expand_wells, isotype_mismatch, validate};

/// Default minimum live events per well.
pub const DEFAULT_MIN_EVENTS: f64 = 1000.0;
/// Default bead curve R² minimum.
pub const DEFAULT_BEAD_R2_MIN: f64 = 0.98;
/// Default saturation multiple k (top concentration ≥ k × Kd).
pub const DEFAULT_SATURATION_K: f64 = 5.0;
pub(crate) const DEFAULT_MW_KDA: f64 = 150.0;
pub(crate) const DEFAULT_VALENCY: f64 = 1.0;
/// NS fit against isotype-subtracted antigens per cell: a larger relative difference is flagged.
pub const CROSS_TOL: f64 = 0.25;
/// Non-specific binding above this share of the top-dose signal is flagged.
pub const NS_SHARE_MAX: f64 = 0.5;

/// Flag: an antibody's F/P was blank and 1 was used.
pub const FP_ASSUMED: &str = "F/P assumed 1 (blank in setup)";
/// Flag: no matched isotype.
pub const NO_ISO: &str = "no matched isotype: NS fit only";
/// Flag: the matched isotype was not run.
pub const ISO_MISSING: &str = "isotype data missing: NS fit only";
/// Flag: isotype F/P blank.
pub const ISO_FP: &str = "isotype F/P unknown: subtracted in PE units (assumes equal F/P)";

/// What FlowGo measured in one well: the live gate's event count and PE gMFI.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WellStat {
    /// Plate ID.
    pub plate_id: String,
    /// Well name, e.g. A01.
    pub well: String,
    /// Sample name it came from.
    pub sample: String,
    /// Live events.
    pub count: Option<f64>,
    /// Geometric mean of the PE parameter in the live gate.
    pub gmfi: Option<f64>,
}

/// The measurements an analysis runs on.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Measurements {
    /// Bead run ID → gMFI of the Low, Med-Low, Med-High and High bead gates.
    pub beads: BTreeMap<String, [Option<f64>; 4]>,
    /// One entry per measured well.
    pub wells: Vec<WellStat>,
}

/// One well's result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WellResult {
    /// The layout's well.
    pub well: Well,
    /// Sample name.
    pub sample: Option<String>,
    /// Live events.
    pub count: Option<f64>,
    /// PE gMFI.
    pub gmfi: Option<f64>,
    /// PE molecules per cell.
    pub pe: Option<f64>,
    /// Mean PE per cell of the row's (or cell line's) no-antibody wells.
    pub blank_pe: Option<f64>,
    /// PE minus the no-antibody background.
    pub net_pe: Option<f64>,
    /// Antibodies bound per cell.
    pub abc: Option<f64>,
    /// Isotype ABC subtracted from this well.
    pub iso_abc: Option<f64>,
    /// Isotype subtracted.
    pub iso_name: Option<String>,
    /// ABC − isotype ABC (the input of the isotype fit).
    pub specific: Option<f64>,
    /// QC flags.
    pub flags: Vec<String>,
}

/// One fit of one cell line × antibody.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FitRow {
    /// Cell line.
    pub cell_line: String,
    /// Antibody.
    pub reagent: String,
    /// Plates pooled.
    pub plates: Vec<String>,
    /// Points fitted, (concentration, y): specific ABC (isotype row) or ABC (NS row).
    pub points: Vec<(f64, f64)>,
    /// The fit.
    pub fit: FitResult,
    /// Antigens per cell = Bmax × valency.
    pub antigens: Option<f64>,
    /// Highest concentration.
    pub top_conc: Option<f64>,
    /// Mean y at the top concentration.
    pub top_specific: Option<f64>,
    /// Kd in nM.
    pub kd_nm: Option<f64>,
    /// "plateau reached" or why not.
    pub saturation: String,
    /// QC flags.
    pub flags: Vec<String>,
    /// Model.
    pub model: Model,
    /// NS row: non-specific ABC at the top concentration.
    pub ns_top: Option<f64>,
    /// NS row: share of the fitted top-dose signal that is non-specific.
    pub ns_share_top: Option<f64>,
    /// The other model's antigens per cell.
    pub cross_antigens: Option<f64>,
    /// NS antigens / isotype-subtracted antigens.
    pub ns_vs_iso: Option<f64>,
}

impl FitRow {
    /// "ND", "fitted" or "not fitted".
    pub fn status(&self) -> &'static str {
        if self.fit.nd {
            "ND"
        } else if self.antigens.is_some() {
            "fitted"
        } else {
            "not fitted"
        }
    }
}

/// The QC limits used.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// Minimum live events per well.
    pub min_live_events: f64,
    /// Bead curve R² minimum.
    pub bead_r2_min: f64,
    /// Saturation multiple k.
    pub saturation_k: f64,
}

/// Everything an analysis gives.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Results {
    /// Setup and data problems.
    pub issues: Vec<Issue>,
    /// Notes that are not problems.
    pub notes: Vec<String>,
    /// Bead curves.
    pub beads: Vec<BeadCurve>,
    /// Wells, by plate, row and column.
    pub wells: Vec<WellResult>,
    /// Fits, by cell line, antibody and model.
    pub fits: Vec<FitRow>,
    /// The QC limits used.
    pub settings: Settings,
}

impl Results {
    /// The bead curve of a run.
    pub fn bead(&self, run: &str) -> Option<&BeadCurve> {
        self.beads.iter().find(|b| b.bead_run == run)
    }

    /// The fit row of a cell line, antibody and model.
    pub fn fit(&self, cell_line: &str, reagent: &str, model: Model) -> Option<&FitRow> {
        self.fits
            .iter()
            .find(|f| f.cell_line == cell_line && f.reagent == reagent && f.model == model)
    }
}

pub(crate) fn antibody_fp(reag: &Reagent) -> (f64, bool) {
    match reag.fp_ratio {
        Some(fp) if fp != 0.0 => (fp, false),
        _ => (1.0, true),
    }
}

/// Picks the isotype for an antibody on a cell line: its matched isotype, or the only isotype run on
/// that cell line (`auto` = true).
fn isotype_picker<'a>(
    setup: &'a Setup,
    wells: &[Well],
) -> impl Fn(&str, &str) -> (Option<String>, bool) + 'a {
    let mut on_line: HashMap<String, BTreeSet<String>> = HashMap::new();
    for w in wells {
        if let Some(r) = w.reagent.as_deref().and_then(|n| setup.reagent(n))
            && r.is_isotype
        {
            on_line
                .entry(w.cell_line.clone())
                .or_default()
                .insert(r.name.clone());
        }
    }
    move |name, line| {
        if let Some(m) = setup
            .reagent(name)
            .and_then(|r| r.matched_isotype.clone())
            .filter(|s| !s.is_empty())
        {
            return (Some(m), false);
        }
        match on_line.get(line) {
            Some(s) if s.len() == 1 => (s.iter().next().cloned(), true),
            _ => (None, false),
        }
    }
}

/// A value read between two concentrations.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Interpolated {
    /// The concentration below, and the mean value there.
    pub low: (f64, f64),
    /// The concentration above, and the mean value there. The same as `low` outside the range.
    pub high: (f64, f64),
    /// How far from `low` to `high` the concentration is, on a log scale.
    pub share: f64,
    /// The value.
    pub value: f64,
    /// The concentration is outside the range, so the nearest value was taken.
    pub outside: bool,
}

/// Linear interpolation of a value on log10 concentration; clamps outside the range.
pub(crate) fn interp_log(pts: &[(f64, f64)], conc: f64) -> Option<Interpolated> {
    let nearest = |at: (f64, f64), outside: bool| Interpolated {
        low: at,
        high: at,
        share: 0.0,
        value: at.1,
        outside,
    };
    let mut by: BTreeMap<u64, (f64, f64, usize)> = BTreeMap::new();
    for &(c, v) in pts {
        if c > 0.0 {
            let e = by.entry(c.to_bits()).or_insert((c, 0.0, 0));
            e.1 += v;
            e.2 += 1;
        }
    }
    // Positive floats order the same as their bit patterns.
    let xy: Vec<(f64, f64)> = by.values().map(|&(c, s, n)| (c, s / n as f64)).collect();
    let (first, last) = (xy.first()?, xy.last()?);
    if conc <= first.0 * (1.0 - 1e-9) {
        return Some(nearest(*first, true));
    }
    if conc >= last.0 * (1.0 + 1e-9) {
        return Some(nearest(*last, true));
    }
    let lc = conc.log10();
    for p in xy.windows(2) {
        let ((x0, y0), (x1, y1)) = (p[0], p[1]);
        if x0 <= conc && conc <= x1 {
            let t = (lc - x0.log10()) / (x1.log10() - x0.log10());
            return Some(Interpolated {
                low: p[0],
                high: p[1],
                share: t,
                value: y0 + t * (y1 - y0),
                outside: false,
            });
        }
    }
    Some(nearest(*last, false))
}

fn mean(v: &[f64]) -> f64 {
    v.iter().sum::<f64>() / v.len() as f64
}

/// The no-antibody wells whose mean PE is a well's background: those of its plate and row, or
/// else those of its plate and cell line.
pub(crate) fn blank_wells(wells: &[WellResult], of: &Well) -> Vec<usize> {
    let find = |matches: &dyn Fn(&Well) -> bool| -> Vec<usize> {
        let blank = |r: &WellResult| {
            r.well.role == Role::Blank && r.pe.is_some() && r.well.plate_id == of.plate_id && matches(&r.well)
        };
        (0..wells.len()).filter(|&i| blank(&wells[i])).collect()
    };
    let row = find(&|w| w.row == of.row);
    if row.is_empty() {
        find(&|w| w.cell_line == of.cell_line)
    } else {
        row
    }
}

fn is_isotype(setup: &Setup, well: &Well) -> bool {
    well.reagent
        .as_deref()
        .and_then(|n| setup.reagent(n))
        .is_some_and(|x| x.is_isotype)
}

/// The wells of isotype `iso` that are subtracted from a well: those on its cell line and plate, or
/// else those on its cell line on any plate.
pub(crate) fn isotype_wells(setup: &Setup, wells: &[WellResult], iso: &str, of: &Well) -> Vec<usize> {
    let all: Vec<usize> = (0..wells.len())
        .filter(|&i| {
            let r = &wells[i];
            r.net_pe.is_some()
                && r.well.reagent.as_deref() == Some(iso)
                && r.well.cell_line == of.cell_line
                && is_isotype(setup, &r.well)
        })
        .collect();
    let own: Vec<usize> = all
        .iter()
        .copied()
        .filter(|&i| wells[i].well.plate_id == of.plate_id)
        .collect();
    if own.is_empty() { all } else { own }
}

/// The concentrations and net PE of these wells.
pub(crate) fn net_points(wells: &[WellResult], at: &[usize]) -> Vec<(f64, f64)> {
    at.iter()
        .filter_map(|&i| Some((wells[i].well.conc_ug_ml, wells[i].net_pe?)))
        .collect()
}

/// The points one model fits for a cell line and antibody, by concentration: the well's index, the
/// concentration and y.
pub(crate) fn fit_points(
    wells: &[WellResult],
    cell_line: &str,
    reagent: &str,
    model: Model,
) -> Vec<(usize, f64, f64)> {
    let mut points: Vec<(usize, f64, f64)> = wells
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            r.well.role == Role::Titration
                && r.well.cell_line == cell_line
                && r.well.reagent.as_deref() == Some(reagent)
        })
        .filter_map(|(i, r)| {
            let y = match model {
                Model::Isotype => r.specific,
                Model::Ns => r.abc,
            };
            y.map(|y| (i, r.well.conc_ug_ml, y))
        })
        .collect();
    points.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.2.total_cmp(&b.2)));
    points
}

/// Runs the analysis.
pub fn analyze(setup: &Setup, data: &Measurements) -> Results {
    let mut issues = validate(setup);
    let mut notes = Vec::new();
    let exp = &setup.experiment;
    let settings = Settings {
        min_live_events: exp.min_live_events.unwrap_or(DEFAULT_MIN_EVENTS),
        bead_r2_min: exp.bead_r2_min.unwrap_or(DEFAULT_BEAD_R2_MIN),
        saturation_k: exp.saturation_k.unwrap_or(DEFAULT_SATURATION_K),
    };
    let mut res = Results {
        issues: Vec::new(),
        notes: Vec::new(),
        beads: Vec::new(),
        wells: Vec::new(),
        fits: Vec::new(),
        settings,
    };
    if issues.iter().any(|i| i.level == Level::Error) {
        res.issues = issues;
        return res;
    }

    // Beads.
    for (bi, run) in setup.beads.iter().enumerate() {
        let Some(g) = data.beads.get(&run.bead_run) else {
            continue;
        };
        let vals: Option<Vec<f64>> = g.iter().copied().collect();
        let curve = vals.and_then(|v| {
            fit_beads(
                &run.bead_run,
                run.pe,
                [v[0], v[1], v[2], v[3]],
                settings.bead_r2_min,
            )
        });
        match curve {
            None => issues.push(Issue::new(
                Level::Error,
                "Beads",
                Some(bi),
                format!("bead run {}: a bead gate has no positive gMFI", run.bead_run),
            )),
            Some(c) => {
                if c.qc != "PASS" {
                    issues.push(Issue::new(
                        Level::Warning,
                        "Beads",
                        Some(bi),
                        format!("bead run {}: {}", run.bead_run, c.qc),
                    ));
                }
                res.beads.push(c);
            }
        }
    }

    // Wells.
    let (wells, _) = expand_wells(setup);
    let stats: HashMap<(&str, &str), &WellStat> = data
        .wells
        .iter()
        .map(|s| ((s.plate_id.as_str(), s.well.as_str()), s))
        .collect();
    let plate_run: HashMap<&str, &str> = setup
        .plates
        .iter()
        .map(|p| (p.plate_id.as_str(), p.bead_run.as_str()))
        .collect();
    let mut out: Vec<WellResult> = Vec::new();
    for w in &wells {
        let mut r = WellResult {
            well: w.clone(),
            sample: None,
            count: None,
            gmfi: None,
            pe: None,
            blank_pe: None,
            net_pe: None,
            abc: None,
            iso_abc: None,
            iso_name: None,
            specific: None,
            flags: Vec::new(),
        };
        let curve = plate_run.get(w.plate_id.as_str()).and_then(|run| res.bead(run));
        match stats.get(&(w.plate_id.as_str(), w.well.as_str())) {
            None => r.flags.push("no data".into()),
            Some(s) => {
                r.sample = Some(s.sample.clone());
                r.count = s.count;
                r.gmfi = s.gmfi;
                if let Some(c) = s.count
                    && c < settings.min_live_events
                {
                    r.flags
                        .push(format!("low events ({c:.0} < {})", settings.min_live_events));
                }
                match (curve, s.gmfi) {
                    (None, _) => r.flags.push("no bead curve".into()),
                    (Some(c), Some(g)) => {
                        r.pe = c.pe_per_cell(g);
                        if g > c.gmfi_max() {
                            r.flags.push("above High bead (extrapolated)".into());
                        } else if g < c.gmfi_min() {
                            r.flags.push("below Low bead (extrapolated)".into());
                        }
                    }
                    _ => {}
                }
            }
        }
        out.push(r);
    }
    out.sort_by(|a, b| {
        (&a.well.plate_id, &a.well.row, a.well.col).cmp(&(&b.well.plate_id, &b.well.row, b.well.col))
    });
    let mut extra: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for s in &data.wells {
        if !wells.iter().any(|w| w.plate_id == s.plate_id && w.well == s.well) {
            extra
                .entry(s.plate_id.as_str())
                .or_default()
                .push(s.well.as_str());
        }
    }
    for (plate, ws) in extra {
        notes.push(format!(
            "{} well(s) of {plate} not in the layout, ignored",
            ws.len()
        ));
    }

    // Background (no-antibody wells) and ABC.
    let backgrounds: Vec<Vec<f64>> = out
        .iter()
        .map(|r| {
            let blanks = blank_wells(&out, &r.well);
            blanks.iter().filter_map(|&i| out[i].pe).collect()
        })
        .collect();
    for (r, background) in out.iter_mut().zip(backgrounds) {
        let Some(pe) = r.pe else { continue };
        if r.well.role != Role::Titration {
            continue;
        }
        if background.is_empty() {
            r.flags
                .push("no no-antibody well: background not subtracted".into());
        } else {
            r.blank_pe = Some(mean(&background));
        }
        let Some(reag) = r.well.reagent.as_deref().and_then(|n| setup.reagent(n)) else {
            continue;
        };
        let net = pe - r.blank_pe.unwrap_or(0.0);
        r.net_pe = Some(net);
        if reag.is_isotype {
            r.abc = reag.fp_ratio.filter(|f| *f != 0.0).map(|fp| net / fp);
        } else {
            let (fp, assumed) = antibody_fp(reag);
            r.abc = Some(net / fp);
            if assumed {
                r.flags.push(FP_ASSUMED.into());
            }
        }
    }

    // Isotype subtraction.
    let pick_iso = isotype_picker(setup, &wells);
    #[allow(clippy::needless_range_loop)] // reads `out` while it will write one entry
    for i in 0..out.len() {
        let r = &out[i];
        if r.abc.is_none() || is_isotype(setup, &r.well) {
            continue;
        }
        let Some(reag) = r.well.reagent.as_deref().and_then(|n| setup.reagent(n)) else {
            continue;
        };
        let (iso, _) = pick_iso(&reag.name, &r.well.cell_line);
        let pts: Vec<(f64, f64)> = match &iso {
            None => Vec::new(),
            Some(iso) => net_points(&out, &isotype_wells(setup, &out, iso, &r.well)),
        };
        let conc = r.well.conc_ug_ml;
        let abc = r.abc.unwrap_or(0.0);
        let r = &mut out[i];
        r.iso_name = iso.clone();
        let Some(iso) = iso else {
            r.flags.push(NO_ISO.into());
            continue;
        };
        let Some(iso_net) = interp_log(&pts, conc) else {
            r.flags.push(ISO_MISSING.into());
            continue;
        };
        let iso_abc = match setup.reagent(&iso).and_then(|x| x.fp_ratio).filter(|f| *f != 0.0) {
            Some(fp) => iso_net.value / fp,
            None => {
                r.flags.push(ISO_FP.into());
                iso_net.value / antibody_fp(reag).0
            }
        };
        r.iso_abc = Some(iso_abc);
        if iso_net.outside {
            r.flags
                .push("concentration outside isotype range (nearest isotype point used)".into());
        }
        r.specific = Some(abc - iso_abc);
    }

    // Fits per cell line × antibody, replicate plates pooled.
    let mut groups: BTreeMap<(String, String), Vec<usize>> = BTreeMap::new();
    for (i, r) in out.iter().enumerate() {
        if r.well.role == Role::Titration
            && let Some(name) = r.well.reagent.as_deref()
            && setup.reagent(name).is_some_and(|x| !x.is_isotype)
        {
            groups
                .entry((r.well.cell_line.clone(), name.to_string()))
                .or_default()
                .push(i);
        }
    }
    let mut fits = Vec::new();
    for ((line, name), idx) in groups {
        let Some(reag) = setup.reagent(&name) else {
            continue;
        };
        let rs: Vec<&WellResult> = idx.iter().map(|&i| &out[i]).collect();
        let plate_ids: Vec<String> = rs
            .iter()
            .map(|r| r.well.plate_id.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let points = |model| -> Vec<(f64, f64)> {
            let points = fit_points(&out, &line, &name, model);
            points.into_iter().map(|(_, c, y)| (c, y)).collect()
        };
        let iso_points = points(Model::Isotype);
        let abc_points = points(Model::Ns);
        let mut i_row = (!iso_points.is_empty()).then(|| {
            fit_row(
                Model::Isotype,
                &line,
                &name,
                reag,
                &plate_ids,
                iso_points,
                &settings,
            )
        });
        let n_abc = abc_points.len();
        let mut n_row = fit_row(Model::Ns, &line, &name, reag, &plate_ids, abc_points, &settings);

        if let Some(ir) = i_row.as_mut() {
            ir.cross_antigens = n_row.antigens;
            n_row.cross_antigens = ir.antigens;
            match (ir.antigens, n_row.antigens) {
                (Some(ia), Some(na)) => {
                    let ratio = na / ia;
                    ir.ns_vs_iso = Some(ratio);
                    n_row.ns_vs_iso = Some(ratio);
                    let d = ratio - 1.0;
                    if d.abs() > CROSS_TOL {
                        let f = format!("NS fit is {:+.0}% vs isotype-subtracted antigens/cell", d * 100.0);
                        ir.flags.push(f.clone());
                        n_row.flags.push(f);
                    }
                }
                (ia, na) if ia.is_none() != na.is_none() && n_abc >= 5 => {
                    let (got, other) = if na.is_some() {
                        ("NS fit", "isotype-subtracted")
                    } else {
                        ("isotype-subtracted", "NS fit")
                    };
                    let f = format!("models disagree: {got} gives a value, {other} is ND");
                    ir.flags.push(f.clone());
                    n_row.flags.push(f);
                }
                _ => {}
            }
        }

        let (iso_name, auto) = pick_iso(&name, &line);
        let iso_rec = iso_name.as_deref().and_then(|n| setup.reagent(n));
        match i_row.as_mut() {
            Some(ir) => {
                if auto {
                    ir.flags.push(format!(
                        "matched isotype blank: used {} (the only isotype on this cell line)",
                        iso_name.as_deref().unwrap_or("")
                    ));
                }
                if let Some(iso) = iso_rec
                    && isotype_mismatch(reag, iso) == Some(true)
                {
                    ir.flags.push(format!("isotype mismatch with {}", iso.name));
                }
                if rs.iter().any(|r| r.flags.iter().any(|f| f == ISO_FP)) {
                    ir.flags.push(ISO_FP.into());
                }
                let miss = rs
                    .iter()
                    .filter(|r| r.abc.is_some() && r.specific.is_none())
                    .count();
                if miss > 0 {
                    ir.flags.push(format!(
                        "isotype data missing for {miss} well(s): left out of the isotype-subtracted fit"
                    ));
                }
            }
            None if iso_rec.is_none() => n_row.flags.push(NO_ISO.into()),
            None if n_abc > 0 => n_row.flags.push(ISO_MISSING.into()),
            None => {}
        }

        let mut shared = Vec::new();
        if rs.iter().any(|r| r.flags.iter().any(|f| f == FP_ASSUMED)) {
            shared.push(FP_ASSUMED.to_string());
        }
        let low = rs
            .iter()
            .filter(|r| r.flags.iter().any(|f| f.starts_with("low events")))
            .count();
        if low > 0 {
            shared.push(format!("low events in {low} well(s)"));
        }
        let nodata = rs
            .iter()
            .filter(|r| r.flags.iter().any(|f| f == "no data"))
            .count();
        if nodata > 0 {
            shared.push(format!("no data for {nodata} well(s)"));
        }
        if rs
            .iter()
            .any(|r| r.well.point == Some(1) && r.flags.iter().any(|f| f == "above High bead (extrapolated)"))
        {
            shared.push("note: top-dose signal above High bead".into());
        }
        for p in &plate_ids {
            if let Some(c) = plate_run.get(p.as_str()).and_then(|run| res.bead(run))
                && c.qc != "PASS"
            {
                shared.push(format!("bead curve {}: {}", c.bead_run, c.qc));
            }
        }
        for mut fr in i_row.into_iter().chain([n_row]) {
            fr.flags.extend(shared.iter().cloned());
            fits.push(fr);
        }
    }
    res.wells = out;
    res.fits = fits;
    res.issues = issues;
    res.notes = notes;
    res
}

fn fit_row(
    model: Model,
    line: &str,
    name: &str,
    reag: &Reagent,
    plates: &[String],
    pts: Vec<(f64, f64)>,
    settings: &Settings,
) -> FitRow {
    let ns = model == Model::Ns;
    // Too few points: fit nothing (as the Python does), so the fit reports n = 0.
    let enough = pts.len() >= if ns { 5 } else { 4 };
    let (x, y): (Vec<f64>, Vec<f64>) = pts.iter().copied().filter(|_| enough).unzip();
    let fit = if ns { ns_fit(&x, &y) } else { one_site_fit(&x, &y) };
    let mut fr = FitRow {
        cell_line: line.to_string(),
        reagent: name.to_string(),
        plates: plates.to_vec(),
        points: pts,
        fit,
        antigens: None,
        top_conc: None,
        top_specific: None,
        kd_nm: None,
        saturation: String::new(),
        flags: Vec::new(),
        model,
        ns_top: None,
        ns_share_top: None,
        cross_antigens: None,
        ns_vs_iso: None,
    };
    let fit = &fr.fit;
    fr.flags.extend(
        fit.flags
            .iter()
            .filter(|f| !fit.nd || f.starts_with("too few"))
            .cloned(),
    );
    if !fr.points.is_empty() {
        let top = fr.points.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
        let at: Vec<f64> = fr.points.iter().filter(|p| p.0 == top).map(|p| p.1).collect();
        fr.top_conc = Some(top);
        fr.top_specific = Some(mean(&at));
    }
    if let (Some(bmax), Some(kd), false) = (fit.bmax, fit.kd, fit.nd) {
        fr.antigens = Some(bmax * reag.valency.filter(|v| *v != 0.0).unwrap_or(DEFAULT_VALENCY));
        fr.kd_nm = Some(kd * 1000.0 / reag.mw_kda.filter(|v| *v != 0.0).unwrap_or(DEFAULT_MW_KDA));
        let top = fr.top_conc.unwrap_or(0.0);
        let ratio = top / kd;
        let k = settings.saturation_k;
        fr.saturation = if ratio >= k {
            "plateau reached".to_string()
        } else {
            format!(
                "not saturated (top conc {ratio:.1}× Kd < {}×): Bmax extrapolated",
                fmt_g(k, 6)
            )
        };
        if fr.saturation != "plateau reached" {
            fr.flags.push(fr.saturation.clone());
        }
        if let Some(r2) = fit.r2
            && r2 < 0.9
        {
            fr.flags.push(format!("poor fit (R² {r2:.2})"));
        }
        if let Some(se) = fit.bmax_se
            && se != 0.0
            && se / bmax > 0.25
        {
            fr.flags.push(if ns {
                "Bmax CI wide (SE > 25%; Bmax and NS trade off: add doses past saturation)".into()
            } else {
                "Bmax imprecise (SE > 25%)".into()
            });
        }
        if fit.at_bound {
            fr.flags.push("Kd at search bound: check curve".into());
        }
        if ns {
            let doses: Vec<f64> = fr.points.iter().map(|p| p.0).filter(|c| *c > 0.0).collect();
            if !doses.is_empty() {
                let lo = doses.iter().copied().fold(f64::INFINITY, f64::min);
                let hi = doses.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                if kd < lo {
                    fr.flags.push(format!(
                        "Kd ({} µg/mL) below the lowest dose ({}): Kd poorly defined",
                        fmt_g(kd, 3),
                        fmt_g(lo, 3)
                    ));
                }
                if kd > hi {
                    fr.flags.push(format!(
                        "Kd ({} µg/mL) above the top dose ({}): Bmax and NS not separable",
                        fmt_g(kd, 3),
                        fmt_g(hi, 3)
                    ));
                }
            }
            if let (Some(total), Some(nsv)) = (fr.fit.predict(top), fr.fit.ns)
                && top > 0.0
                && total != 0.0
                && nsv * top / total > NS_SHARE_MAX
            {
                fr.flags.push(format!(
                    "non-specific is {:.0}% of the top-dose signal",
                    nsv * top / total * 100.0
                ));
            }
        }
    } else if fit.nd && fr.points.len() >= if ns { 5 } else { 4 } {
        fr.flags.push(if ns {
            "ND: no saturable binding above the non-specific line (NS fit)".into()
        } else {
            "ND: no specific binding above isotype".into()
        });
    }
    if ns
        && let (Some(nsv), Some(top)) = (fr.fit.ns, fr.top_conc)
        && top != 0.0
    {
        let nt = nsv * top;
        fr.ns_top = Some(nt);
        fr.ns_share_top = fr.fit.predict(top).filter(|t| *t != 0.0).map(|t| nt / t);
    }
    fr
}
