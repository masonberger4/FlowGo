//! Standard curves and sample concentrations from per-well bead statistics.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::curve::{Curve, ModelChoice, fit_curve};
use crate::num::mean_sd;

/// Beads A (smaller) or Beads B (larger).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum BeadSet {
    /// Beads A, the smaller set.
    A,
    /// Beads B, the larger set.
    B,
}

/// One analyte of the kit panel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Analyte {
    /// Name as the kit lists it.
    pub name: String,
    /// Its bead set.
    pub set: BeadSet,
    /// The number of its bead ID: 4 for A4.
    pub bead_id: u32,
    /// Concentration of the top standard (C7 in most kits).
    pub top_concentration: f64,
    /// Concentration units.
    pub units: String,
    /// This analyte's curve form, in place of the plate's setting.
    pub model: Option<ModelChoice>,
}

impl Default for Analyte {
    fn default() -> Self {
        Self {
            name: String::new(),
            set: BeadSet::A,
            bead_id: 0,
            top_concentration: 0.0,
            units: "pg/mL".into(),
            model: None,
        }
    }
}

/// A standard well and its level: 0 is the blank (C0), `top_level` the top standard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StandardWell {
    /// Well name, such as A1.
    pub well: String,
    /// Standard level: 0 is the blank (C0).
    pub level: u8,
}

/// A sample well. Wells sharing a sample name are replicates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SampleWell {
    /// Well name, such as A1.
    pub well: String,
    /// Sample name.
    pub sample: String,
    /// The sample's dilution before the assay; concentrations are multiplied by it.
    pub dilution: f64,
}

impl Default for SampleWell {
    fn default() -> Self {
        Self {
            well: String::new(),
            sample: String::new(),
            dilution: 1.0,
        }
    }
}

/// A well left out of the analysis: of one analyte, or of all with `analyte` unset.
/// An excluded standard does not shape the curve or the limits; an excluded sample well is not
/// averaged. Both stay in the results, flagged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Exclusion {
    /// Well name, such as A1.
    pub well: String,
    /// The analyte, or none for every analyte.
    pub analyte: Option<String>,
}

/// Thresholds and choices.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Which form was fitted.
    pub model: ModelChoice,
    /// Bead populations with fewer events are flagged. BioLegend's software flags under 100.
    pub min_beads: usize,
    /// Replicates whose concentrations vary more (percent CV) are flagged. BioLegend's: 30.
    pub max_cv: f64,
    /// Standards whose back-calculated recovery falls outside this range (percent) are flagged.
    /// FlowGo's choice (a common immunoassay range); BioLegend's manual names none.
    pub recovery: (f64, f64),
    /// Limit of detection: the blank's mean MFI plus this many sd, read off the curve.
    /// FlowGo's choice; BioLegend's manual does not give its rule.
    pub lod_sd: f64,
    /// Limit of quantification: the blank's mean MFI plus this many sd, read off the curve.
    /// FlowGo's choice (the usual 10 sd); BioLegend's manual shows an LOQ without its rule.
    pub loq_sd: f64,
    /// Show and average concentrations below the limit of detection (still flagged), as
    /// BioLegend's "Show Concentrations outside LOD"; off, they read "<LOD".
    pub show_below_lod: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            model: ModelChoice::Auto,
            min_beads: 100,
            max_cv: 30.0,
            recovery: (70.0, 130.0),
            lod_sd: 2.0,
            loq_sd: 10.0,
            show_below_lod: false,
        }
    }
}

/// What the analysis needs to know about the plate and the kit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Setup {
    /// Per analyte.
    pub analytes: Vec<Analyte>,
    /// Fold dilution between standard levels (4 in LEGENDplex kits).
    pub standard_dilution: f64,
    /// Level of the top standard (7: C7).
    pub top_level: u8,
    /// Each standard level.
    pub standards: Vec<StandardWell>,
    /// Per sample and analyte.
    pub samples: Vec<SampleWell>,
    /// Wells left out.
    pub excluded: Vec<Exclusion>,
    /// Thresholds and choices.
    pub settings: Settings,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            analytes: Vec::new(),
            standard_dilution: 4.0,
            top_level: 7,
            standards: Vec::new(),
            samples: Vec::new(),
            excluded: Vec::new(),
            settings: Settings::default(),
        }
    }
}

/// Median reporter MFI and event count of one bead population in one well.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BeadStat {
    /// Median reporter MFI.
    pub mfi: f64,
    /// Bead events.
    pub count: usize,
}

/// Bead statistics per well, then per analyte name.
pub type Measurements = BTreeMap<String, BTreeMap<String, BeadStat>>;

/// Why a value needs a second look.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Flag {
    /// No bead statistic for this analyte in this well.
    NoData,
    /// No standard curve for this analyte.
    NoCurve,
    /// Fewer beads than `min_beads`.
    LowBeadCount,
    /// MFI at or below the limit of detection.
    BelowLod,
    /// Above the limit of detection but below the lowest standard: extrapolated.
    BelowLowestStandard,
    /// Above the top standard: extrapolated.
    AboveTopStandard,
    /// MFI at or above the curve's top asymptote: no concentration.
    AboveCurve,
    /// Replicates' CV above `max_cv`.
    HighCv,
    /// A standard's recovery outside the accepted range.
    PoorRecovery,
    /// Left out of the analysis by the user.
    Excluded,
}

impl Flag {
    /// Short text for reports.
    pub fn label(self) -> &'static str {
        match self {
            Flag::NoData => "no data",
            Flag::NoCurve => "no curve",
            Flag::LowBeadCount => "low bead count",
            Flag::BelowLod => "<LOD",
            Flag::BelowLowestStandard => "below lowest standard",
            Flag::AboveTopStandard => "above top standard",
            Flag::AboveCurve => ">curve",
            Flag::HighCv => "high CV",
            Flag::PoorRecovery => "poor recovery",
            Flag::Excluded => "excluded",
        }
    }
}

/// A problem with the setup or the data as a whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    /// Analyte name.
    pub analyte: Option<String>,
    /// What is wrong.
    pub message: String,
}

/// One standard level of one analyte.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StandardPoint {
    /// Standard level: 0 is the blank (C0).
    pub level: u8,
    /// Its known concentration.
    pub expected: f64,
    /// Mean MFI of the replicates.
    pub mfi_mean: f64,
    /// Percent CV of the replicates' MFI.
    pub mfi_cv: f64,
    /// Replicate wells.
    pub replicates: usize,
    /// Concentration read back off the curve from the mean MFI.
    pub back_calculated: Option<f64>,
    /// Back-calculated over expected, percent.
    pub recovery: Option<f64>,
    /// Flags raised.
    pub flags: Vec<Flag>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
/// One analyte's curve, standards and limit of detection.
pub struct AnalyteResult {
    /// Name as the kit lists it.
    pub name: String,
    /// Concentration units.
    pub units: String,
    /// The fitted standard curve, when there is one.
    pub curve: Option<Curve>,
    /// Each standard level.
    pub standards: Vec<StandardPoint>,
    /// MFI threshold of the limit of detection.
    pub lod_mfi: Option<f64>,
    /// Limit of detection, in the assay well.
    pub lod: Option<f64>,
    /// MFI at the limit of quantification.
    pub loq_mfi: Option<f64>,
    /// Limit of quantification, in concentration (before any sample dilution).
    pub loq: Option<f64>,
    /// Lowest standard concentration above the blank.
    pub lowest_standard: f64,
    /// Top standard concentration.
    pub top_standard: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
/// One analyte in one well.
pub struct WellResult {
    /// Well name, such as A1.
    pub well: String,
    /// The sample's name, or "C3" for a standard.
    pub sample: String,
    /// True for a standard well.
    pub is_standard: bool,
    /// Analyte name.
    pub analyte: String,
    /// Median reporter MFI.
    pub mfi: Option<f64>,
    /// Bead events.
    pub count: usize,
    /// Concentration in the assay well.
    pub concentration: Option<f64>,
    /// Sample dilution factor.
    pub dilution: f64,
    /// Concentration × dilution.
    pub final_concentration: Option<f64>,
    /// Flags raised.
    pub flags: Vec<Flag>,
}

/// Replicates of one sample for one analyte.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SampleResult {
    /// Sample name.
    pub sample: String,
    /// Analyte name.
    pub analyte: String,
    /// The wells.
    pub wells: Vec<String>,
    /// Mean of the replicates' final concentrations that have one.
    pub mean: Option<f64>,
    /// Percent CV of those, with two or more.
    pub cv: Option<f64>,
    /// The limit of detection times the dilution, to report "< value".
    pub lod: Option<f64>,
    /// Flags raised.
    pub flags: Vec<Flag>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
/// Everything the analysis found.
pub struct Results {
    /// Per analyte.
    pub analytes: Vec<AnalyteResult>,
    /// The wells.
    pub wells: Vec<WellResult>,
    /// Per sample and analyte.
    pub samples: Vec<SampleResult>,
    /// Problems with the setup or data.
    pub issues: Vec<Issue>,
}

/// Concentration of standard `level`: the top standard divided by `dilution` per level
/// below the top; level 0 is the blank.
pub fn standard_concentration(top: f64, dilution: f64, top_level: u8, level: u8) -> f64 {
    if level == 0 {
        0.0
    } else {
        top / dilution.powi(i32::from(top_level) - i32::from(level))
    }
}

fn cv(values: &[f64]) -> f64 {
    let (m, s) = mean_sd(values);
    if m != 0.0 { s / m.abs() * 100.0 } else { f64::NAN }
}

fn push(flags: &mut Vec<Flag>, f: Flag) {
    if !flags.contains(&f) {
        flags.push(f);
    }
}

/// Fits each analyte's standard curve and reads every sample off it.
pub fn analyze(setup: &Setup, data: &Measurements) -> Results {
    let s = &setup.settings;
    let mut out = Results::default();
    let issue = |a: Option<&str>, m: String| Issue {
        analyte: a.map(str::to_string),
        message: m,
    };
    if setup.analytes.is_empty() {
        out.issues
            .push(issue(None, "The kit panel lists no analytes.".into()));
    }
    if setup.standards.iter().all(|w| w.level == 0) {
        out.issues
            .push(issue(None, "No standard wells above the blank are set.".into()));
    }
    if setup.standard_dilution.is_nan() || setup.standard_dilution <= 1.0 {
        out.issues.push(issue(
            None,
            "The standard dilution factor must be above 1.".into(),
        ));
    }

    for an in &setup.analytes {
        let name = an.name.as_str();
        let stat = |well: &str| data.get(well).and_then(|m| m.get(name)).copied();
        let excluded = |well: &str| {
            setup
                .excluded
                .iter()
                .any(|e| e.well == well && e.analyte.as_deref().is_none_or(|a| a == name))
        };
        let conc = |level: u8| {
            standard_concentration(
                an.top_concentration,
                setup.standard_dilution,
                setup.top_level,
                level,
            )
        };

        // Standards, grouped by level.
        let mut by_level: BTreeMap<u8, Vec<(String, BeadStat)>> = BTreeMap::new();
        let mut points = Vec::new();
        let mut left_out = Vec::new();
        for w in &setup.standards {
            match stat(&w.well) {
                Some(b) if b.mfi.is_finite() && excluded(&w.well) => left_out.push((w, b)),
                Some(b) if b.mfi.is_finite() => {
                    if w.level > 0 {
                        points.push((conc(w.level), b.mfi));
                    }
                    by_level.entry(w.level).or_default().push((w.well.clone(), b));
                }
                _ => out.issues.push(issue(
                    Some(name),
                    format!("Standard well {} has no {name} beads.", w.well),
                )),
            }
        }
        let curve = fit_curve(&points, an.model.unwrap_or(s.model));
        if curve.is_none() {
            out.issues.push(issue(
                Some(name),
                "Not enough standards to fit a curve (four levels above the blank are needed).".into(),
            ));
        }

        // Limit of detection from the blank.
        let blanks: Vec<f64> = by_level
            .get(&0)
            .map(|v| v.iter().map(|(_, b)| b.mfi).collect())
            .unwrap_or_default();
        if blanks.is_empty() {
            out.issues.push(issue(
                Some(name),
                "No blank (C0) wells: no limit of detection.".into(),
            ));
        } else if blanks.len() < 2 {
            out.issues.push(issue(
                Some(name),
                "One blank (C0) well: the limits use its MFI without an sd.".into(),
            ));
        }
        // The blank's mean plus `k` sd, as MFI and read off the curve.
        let limit = |k: f64| -> (Option<f64>, Option<f64>) {
            if blanks.is_empty() {
                return (None, None);
            }
            let (m, sd) = mean_sd(&blanks);
            let margin = k * if sd.is_finite() { sd } else { 0.0 };
            let y = match &curve {
                // A blank below the curve's floor: the floor plus the blank's margin.
                Some(c) if m + margin <= c.a.min(c.d) => c.a.min(c.d) + margin.max(1e-6 * c.a.abs().max(1.0)),
                _ => m + margin,
            };
            match &curve {
                Some(c) => match c.concentration(y) {
                    Some(x) => (Some(y), Some(x)),
                    None => (None, None),
                },
                None => (Some(y), None),
            }
        };
        let (lod_mfi, lod) = limit(s.lod_sd);
        let (loq_mfi, loq) = limit(s.loq_sd);
        if curve.is_some() && !blanks.is_empty() && lod.is_none() {
            out.issues.push(issue(
                Some(name),
                "The limit of detection falls above the curve's top.".into(),
            ));
        }

        let mut standards = Vec::new();
        for (level, wells) in &by_level {
            let mfis: Vec<f64> = wells.iter().map(|(_, b)| b.mfi).collect();
            let (mean, _) = mean_sd(&mfis);
            let expected = conc(*level);
            let back = curve.as_ref().and_then(|c| c.concentration(mean));
            let recovery = back.filter(|_| expected > 0.0).map(|b| b / expected * 100.0);
            let mut flags = Vec::new();
            if recovery.is_some_and(|r| r < s.recovery.0 || r > s.recovery.1)
                || (*level > 0 && curve.is_some() && back.is_none())
            {
                push(&mut flags, Flag::PoorRecovery);
            }
            if wells.iter().any(|(_, b)| b.count < s.min_beads) {
                push(&mut flags, Flag::LowBeadCount);
            }
            standards.push(StandardPoint {
                level: *level,
                expected,
                mfi_mean: mean,
                mfi_cv: cv(&mfis),
                replicates: wells.len(),
                back_calculated: back,
                recovery,
                flags,
            });
            for (well, b) in wells {
                let c = curve.as_ref().and_then(|c| c.concentration(b.mfi));
                out.wells.push(WellResult {
                    well: well.clone(),
                    sample: format!("C{level}"),
                    is_standard: true,
                    analyte: an.name.clone(),
                    mfi: Some(b.mfi),
                    count: b.count,
                    concentration: c,
                    dilution: 1.0,
                    final_concentration: c,
                    flags: if b.count < s.min_beads {
                        vec![Flag::LowBeadCount]
                    } else {
                        Vec::new()
                    },
                });
            }
        }

        for (w, b) in left_out {
            let c = curve.as_ref().and_then(|c| c.concentration(b.mfi));
            out.wells.push(WellResult {
                well: w.well.clone(),
                sample: format!("C{}", w.level),
                is_standard: true,
                analyte: an.name.clone(),
                mfi: Some(b.mfi),
                count: b.count,
                concentration: c,
                dilution: 1.0,
                final_concentration: c,
                flags: vec![Flag::Excluded],
            });
        }

        let lowest = by_level
            .keys()
            .copied()
            .filter(|l| *l > 0)
            .min()
            .map(conc)
            .unwrap_or(f64::NAN);
        let top = by_level
            .keys()
            .copied()
            .filter(|l| *l > 0)
            .max()
            .map(conc)
            .unwrap_or(f64::NAN);

        // Samples.
        let mut groups: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for w in &setup.samples {
            let dilution = if w.dilution > 0.0 { w.dilution } else { 1.0 };
            let mut flags = Vec::new();
            let b = stat(&w.well).filter(|b| b.mfi.is_finite());
            let mut c = None;
            match (&curve, b) {
                (_, None) => push(&mut flags, Flag::NoData),
                (None, Some(_)) => push(&mut flags, Flag::NoCurve),
                (Some(cu), Some(b)) => {
                    let (lo, hi) = (cu.a.min(cu.d), cu.a.max(cu.d));
                    if b.mfi >= hi {
                        push(&mut flags, Flag::AboveCurve);
                    } else if b.mfi <= lo || lod_mfi.is_some_and(|l| b.mfi <= l) {
                        push(&mut flags, Flag::BelowLod);
                        c = cu.concentration(b.mfi);
                    } else {
                        c = cu.concentration(b.mfi);
                        if c.is_some_and(|x| x < lowest) {
                            push(&mut flags, Flag::BelowLowestStandard);
                        }
                        if c.is_some_and(|x| x > top) {
                            push(&mut flags, Flag::AboveTopStandard);
                        }
                    }
                }
            }
            if b.is_some_and(|b| b.count < s.min_beads) {
                push(&mut flags, Flag::LowBeadCount);
            }
            if excluded(&w.well) {
                push(&mut flags, Flag::Excluded);
            }
            groups.entry(w.sample.as_str()).or_default().push(out.wells.len());
            out.wells.push(WellResult {
                well: w.well.clone(),
                sample: w.sample.clone(),
                is_standard: false,
                analyte: an.name.clone(),
                mfi: b.map(|b| b.mfi),
                count: b.map_or(0, |b| b.count),
                concentration: c,
                dilution,
                final_concentration: c.map(|x| x * dilution),
                flags,
            });
        }
        for (sample, idx) in groups {
            let wells: Vec<&WellResult> = idx.iter().map(|&i| &out.wells[i]).collect();
            // Values flagged <LOD or >curve are not averaged.
            let vals: Vec<f64> = wells
                .iter()
                .filter(|w| s.show_below_lod || !w.flags.contains(&Flag::BelowLod))
                .filter(|w| !w.flags.contains(&Flag::Excluded))
                .filter_map(|w| w.final_concentration)
                .collect();
            let mut flags = Vec::new();
            for w in &wells {
                for f in &w.flags {
                    push(&mut flags, *f);
                }
            }
            let (mean, cvv) = if vals.is_empty() {
                (None, None)
            } else {
                let (m, _) = mean_sd(&vals);
                (Some(m), (vals.len() > 1).then(|| cv(&vals)))
            };
            if cvv.is_some_and(|c| c > s.max_cv) {
                push(&mut flags, Flag::HighCv);
            }
            let dil = wells.first().map_or(1.0, |w| w.dilution);
            out.samples.push(SampleResult {
                sample: sample.to_string(),
                analyte: an.name.clone(),
                wells: wells.iter().map(|w| w.well.clone()).collect(),
                mean,
                cv: cvv,
                lod: lod.map(|l| l * dil),
                flags,
            });
        }

        out.analytes.push(AnalyteResult {
            name: an.name.clone(),
            units: an.units.clone(),
            curve,
            standards,
            lod_mfi,
            lod,
            loq_mfi,
            loq,
            lowest_standard: lowest,
            top_standard: top,
        });
    }
    out
}
