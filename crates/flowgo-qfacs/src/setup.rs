//! The analysis setup: experiment settings, bead runs, reagents, cell lines,
//! plates and the plate layout, as the qFACS setup workbook holds them.

use serde::{Deserialize, Serialize};

/// Plate rows.
pub const ROWS: &str = "ABCDEFGH";
/// Plate columns.
pub const NCOLS: u32 = 12;

/// Experiment-wide settings. Blank QC limits take the defaults.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Experiment {
    /// Experiment ID.
    pub experiment_id: String,
    /// PE parameter the gMFI is taken on.
    pub pe_parameter: String,
    /// Name of the live gate the cells' gMFI comes from.
    pub live_gate: String,
    /// Wells with fewer live events are flagged (default 1000).
    pub min_live_events: Option<f64>,
    /// Bead curve R² minimum (default 0.98).
    pub bead_r2_min: Option<f64>,
    /// Saturated when the top concentration is at least k × Kd (default 5).
    pub saturation_k: Option<f64>,
    /// Cells fixed after staining (noted on the results' Summary).
    pub fixed_after_staining: bool,
}

/// One Quantibrite PE bead tube.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BeadRun {
    /// Bead run ID that plates point to.
    pub bead_run: String,
    /// Kit lot number.
    pub kit_lot: String,
    /// PE molecules per bead of the Low, Med-Low, Med-High and High beads (lot flyer).
    pub pe: [f64; 4],
}

/// A PE antibody or isotype control.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reagent {
    /// Name used in the layout.
    pub name: String,
    /// Target antigen.
    pub target: String,
    /// An isotype control.
    pub is_isotype: bool,
    /// Host species.
    pub host: String,
    /// Isotype or Fc.
    pub isotype: String,
    /// PE molecules per antibody. Blank on an antibody = 1 (flagged); blank on an isotype =
    /// subtracted in PE units.
    pub fp_ratio: Option<f64>,
    /// Antigens per antibody bound (blank = 1).
    pub valency: Option<f64>,
    /// Molecular weight in kDa for Kd in nM (blank = 150).
    pub mw_kda: Option<f64>,
    /// Name of the isotype subtracted from this antibody (blank = the only isotype on the cell line).
    pub matched_isotype: Option<String>,
    /// Clone, shown in the results only.
    pub clone: String,
    /// Catalog number, shown in the results only.
    pub catalog: String,
    /// Lot number, shown in the results only.
    pub lot: String,
}

/// A cell line.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CellLine {
    /// Name used in the layout.
    pub cell_line: String,
    /// Source or internal ID.
    pub source_id: String,
}

/// A plate and the bead run that calibrates it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Plate {
    /// Plate ID.
    pub plate_id: String,
    /// Bead run ID.
    pub bead_run: String,
}

/// One plate row of the layout: a titration left to right from the top concentration.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LayoutLine {
    /// Plate ID.
    pub plate_id: String,
    /// Row letter, A to H.
    pub row: String,
    /// Cell line.
    pub cell_line: String,
    /// Reagent name.
    pub reagent: String,
    /// Top concentration, final, µg/mL.
    pub top_conc_ug_ml: f64,
    /// Dilution factor between points (greater than 1).
    pub dilution_factor: f64,
    /// First column of the titration.
    pub first_col: u32,
    /// Number of points.
    pub n_points: u32,
    /// No-antibody (cells and buffer) columns.
    pub blank_cols: Vec<u32>,
}

/// The whole setup.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Setup {
    /// Experiment settings.
    pub experiment: Experiment,
    /// Bead runs.
    pub beads: Vec<BeadRun>,
    /// Reagents.
    pub reagents: Vec<Reagent>,
    /// Cell lines.
    pub cell_lines: Vec<CellLine>,
    /// Plates.
    pub plates: Vec<Plate>,
    /// Layout lines.
    pub layout: Vec<LayoutLine>,
}

impl Setup {
    /// The reagent of a name.
    pub fn reagent(&self, name: &str) -> Option<&Reagent> {
        self.reagents.iter().find(|r| r.name == name)
    }
}

/// Whether a well is part of a titration or a no-antibody background well.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// A titration point.
    Titration,
    /// A no-antibody well.
    Blank,
}

/// One well of the layout.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Well {
    /// Plate ID.
    pub plate_id: String,
    /// Well name, e.g. A01.
    pub well: String,
    /// Row letter.
    pub row: String,
    /// Column, 1 to 12.
    pub col: u32,
    /// Cell line.
    pub cell_line: String,
    /// Reagent; `None` for a no-antibody well.
    pub reagent: Option<String>,
    /// Final concentration, µg/mL (0 for a no-antibody well).
    pub conc_ug_ml: f64,
    /// Role.
    pub role: Role,
    /// Titration point, 1 = top concentration.
    pub point: Option<u32>,
    /// Index of the layout line it comes from.
    pub layout_line: usize,
}

/// Severity of a setup or data problem.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// Blocks the analysis.
    Error,
    /// Flagged; the analysis continues.
    Warning,
}

/// A setup or data problem.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Issue {
    /// Severity.
    pub level: Level,
    /// Section of the setup: Experiment, Beads, Reagents, Plates, Layout or Data.
    pub section: String,
    /// Index of the entry in that section, when it is one entry.
    pub index: Option<usize>,
    /// What is wrong.
    pub message: String,
}

impl Issue {
    pub(crate) fn new(level: Level, section: &str, index: Option<usize>, message: String) -> Self {
        Issue {
            level,
            section: section.to_string(),
            index,
            message,
        }
    }
}

/// Well name, e.g. ("A", 1) -> "A01".
pub fn well_name(row: &str, col: u32) -> String {
    format!("{row}{col:02}")
}

/// Expands the layout into one record per well, with the layout's own errors.
pub fn expand_wells(setup: &Setup) -> (Vec<Well>, Vec<Issue>) {
    let mut wells: Vec<Well> = Vec::new();
    let mut issues = Vec::new();
    for (li, rec) in setup.layout.iter().enumerate() {
        let err = |m: String| Issue::new(Level::Error, "Layout", Some(li), m);
        let (first, n, df, top) = (
            rec.first_col,
            rec.n_points,
            rec.dilution_factor,
            rec.top_conc_ug_ml,
        );
        let mut new = Vec::new();
        if n < 1 || first < 1 || first + n - 1 > NCOLS {
            issues.push(err(format!(
                "points run from column {first} to {}; columns must be 1-{NCOLS}",
                (first + n).saturating_sub(1)
            )));
        } else if df.partial_cmp(&1.0) != Some(std::cmp::Ordering::Greater) {
            issues.push(err(format!("dilution factor must be greater than 1, got {df}")));
        } else {
            for k in 0..n {
                let c = first + k;
                new.push(Well {
                    plate_id: rec.plate_id.clone(),
                    well: well_name(&rec.row, c),
                    row: rec.row.clone(),
                    col: c,
                    cell_line: rec.cell_line.clone(),
                    reagent: Some(rec.reagent.clone()),
                    conc_ug_ml: top / df.powi(k as i32),
                    role: Role::Titration,
                    point: Some(k + 1),
                    layout_line: li,
                });
            }
        }
        for &c in &rec.blank_cols {
            if !(1..=NCOLS).contains(&c) {
                issues.push(err(format!("no-antibody column {c} is outside 1-{NCOLS}")));
                continue;
            }
            new.push(Well {
                plate_id: rec.plate_id.clone(),
                well: well_name(&rec.row, c),
                row: rec.row.clone(),
                col: c,
                cell_line: rec.cell_line.clone(),
                reagent: None,
                conc_ug_ml: 0.0,
                role: Role::Blank,
                point: None,
                layout_line: li,
            });
        }
        for w in new {
            match wells
                .iter()
                .find(|o| o.plate_id == w.plate_id && o.well == w.well)
            {
                None => wells.push(w),
                Some(o) if o.role == Role::Blank && w.role == Role::Blank && o.cell_line == w.cell_line => {}
                Some(o) => issues.push(err(format!(
                    "well {} on plate {} is also used by layout line {}",
                    w.well,
                    w.plate_id,
                    o.layout_line + 1
                ))),
            }
        }
    }
    (wells, issues)
}

/// Checks that every name the setup uses is defined and every value is usable.
pub fn validate(setup: &Setup) -> Vec<Issue> {
    let mut out = Vec::new();
    let e = |s: &str, i: Option<usize>, m: String| Issue::new(Level::Error, s, i, m);
    let w = |s: &str, i: Option<usize>, m: String| Issue::new(Level::Warning, s, i, m);
    if setup.experiment.pe_parameter.trim().is_empty() {
        out.push(e("Experiment", None, "PE parameter is blank".into()));
    }
    for (i, b) in setup.beads.iter().enumerate() {
        if b.bead_run.trim().is_empty() {
            out.push(e("Beads", Some(i), "bead run ID is blank".into()));
        }
        if b.pe.iter().any(|v| !pos(*v)) {
            out.push(e(
                "Beads",
                Some(i),
                format!(
                    "bead run {}: PE per bead must be above 0 for all four levels",
                    b.bead_run
                ),
            ));
        } else if b.pe.windows(2).any(|p| p[0] >= p[1]) {
            out.push(e(
                "Beads",
                Some(i),
                format!("bead run {}: PE per bead must rise from Low to High", b.bead_run),
            ));
        }
    }
    for (i, r) in setup.reagents.iter().enumerate() {
        if r.name.trim().is_empty() {
            out.push(e("Reagents", Some(i), "name is blank".into()));
        }
        for (v, what) in [(r.fp_ratio, "F/P"), (r.valency, "valency"), (r.mw_kda, "MW")] {
            if v.is_some_and(|v| !pos(v)) {
                out.push(e(
                    "Reagents",
                    Some(i),
                    format!("{}: {what} must be above 0", r.name),
                ));
            }
        }
        if let Some(iso) = r.matched_isotype.as_deref().filter(|s| !s.is_empty()) {
            match setup.reagent(iso) {
                None => out.push(e(
                    "Reagents",
                    Some(i),
                    format!("{}: matched isotype {iso} is not a reagent", r.name),
                )),
                Some(rec) if !rec.is_isotype => out.push(e(
                    "Reagents",
                    Some(i),
                    format!("{}: matched isotype {iso} is not marked as an isotype", r.name),
                )),
                Some(rec) => {
                    if isotype_mismatch(r, rec) == Some(true) {
                        out.push(w(
                            "Reagents",
                            Some(i),
                            format!(
                                "isotype mismatch: {} is {} {} but {} is {} {}",
                                r.name, r.host, r.isotype, rec.name, rec.host, rec.isotype
                            ),
                        ));
                    }
                }
            }
        }
    }
    for (i, p) in setup.plates.iter().enumerate() {
        if !setup.beads.iter().any(|b| b.bead_run == p.bead_run) {
            out.push(e(
                "Plates",
                Some(i),
                format!(
                    "plate {}: bead run '{}' is not on the bead list",
                    p.plate_id, p.bead_run
                ),
            ));
        }
    }
    for (i, l) in setup.layout.iter().enumerate() {
        if !setup.plates.iter().any(|p| p.plate_id == l.plate_id) {
            out.push(e(
                "Layout",
                Some(i),
                format!("plate '{}' is not on the plate list", l.plate_id),
            ));
        }
        if l.row.len() != 1 || !ROWS.contains(l.row.as_str()) {
            out.push(e(
                "Layout",
                Some(i),
                format!("row '{}' must be one of A-H", l.row),
            ));
        }
        if !setup.cell_lines.iter().any(|c| c.cell_line == l.cell_line) {
            out.push(e(
                "Layout",
                Some(i),
                format!("cell line '{}' is not on the cell line list", l.cell_line),
            ));
        }
        if setup.reagent(&l.reagent).is_none() {
            out.push(e(
                "Layout",
                Some(i),
                format!("reagent '{}' is not on the reagent list", l.reagent),
            ));
        }
        if !pos(l.top_conc_ug_ml) {
            out.push(e("Layout", Some(i), "top concentration must be above 0".into()));
        }
    }
    out.extend(expand_wells(setup).1);
    out
}

fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// True when host or isotype differ, false when they match, `None` when either is blank.
pub fn isotype_mismatch(ab: &Reagent, iso: &Reagent) -> Option<bool> {
    if [&ab.host, &ab.isotype, &iso.host, &iso.isotype]
        .iter()
        .any(|s| s.trim().is_empty())
    {
        return None;
    }
    Some(norm(&ab.host) != norm(&iso.host) || norm(&ab.isotype) != norm(&iso.isotype))
}

/// A finite number above 0.
pub(crate) fn pos(v: f64) -> bool {
    v.is_finite() && v > 0.0
}
