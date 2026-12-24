//! The math behind the qFACS screen's numbers (`math.qfacs`): the bead line,
//! a well from its geometric mean to antibodies per cell, and a binding fit
//! up to antigens per cell.
//!
//! The numbers are those of the last run, which are the ones on the screen,
//! even when the workspace has changed since. `flowgo-qfacs` gives the
//! working (`well_work`, `fit_row_work`, `BeadCurve::work`).

use flowgo_qfacs::{
    BEAD_LABELS, BeadCurve, FitRow, FitRowWork, FitWork, LinearWork, Model, NdReason, Results, WellResult,
    WellWork, fit_row_work, sig3, well_work,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::AppError;
use crate::math::{Math, MathInput, MathRow, MathTable, Open, arg, input, num, step};
use crate::qfacs::{LastRun, find_population};
use crate::session::Session;

/// The arguments of `math.qfacs`: one number of the last run.
#[derive(Debug, Deserialize)]
#[serde(tag = "of", rename_all = "snake_case")]
pub enum QfacsMathArgs {
    /// A number of a bead run's line.
    Bead {
        /// The bead run.
        bead_run: String,
        /// Which number.
        number: BeadNumber,
    },
    /// A number of a well.
    Well {
        /// The plate.
        plate: String,
        /// The well, such as A01.
        well: String,
        /// Which number, or nothing for the last one the well has.
        #[serde(default)]
        number: Option<WellNumber>,
    },
    /// A number of a fit.
    Fit {
        /// The cell line.
        cell_line: String,
        /// The antibody.
        reagent: String,
        /// The model.
        model: Model,
        /// Which number.
        number: FitNumber,
    },
}

/// A number of a bead line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BeadNumber {
    /// Its slope.
    Slope,
    /// Its intercept.
    Intercept,
    /// Its R².
    R2,
}

/// A number of a well, in the order they are worked out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WellNumber {
    /// PE molecules per cell.
    Pe,
    /// PE per cell less the background.
    NetPe,
    /// Antibodies bound per cell.
    Abc,
    /// ABC less the isotype's.
    Specific,
}

/// A number of a fit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FitNumber {
    /// Antigens per cell.
    Antigens,
    /// Bmax.
    Bmax,
    /// The non-specific slope.
    Ns,
    /// Kd.
    Kd,
    /// R².
    R2,
    /// The NS fit's antigens per cell over the isotype-subtracted fit's.
    NsVsIso,
}

fn command(args: Value) -> Open {
    Open {
        command: "math.qfacs",
        args,
    }
}

fn open_bead(bead_run: &str, number: &str) -> Open {
    command(json!({ "of": "bead", "bead_run": bead_run, "number": number }))
}

fn open_well(well: &WellResult, number: &str) -> Open {
    command(json!({ "of": "well", "plate": well.well.plate_id, "well": well.well.well, "number": number }))
}

fn open_fit(row: &FitRow, model: Model, number: &str) -> Open {
    command(json!({
        "of": "fit", "cell_line": row.cell_line, "reagent": row.reagent, "model": model, "number": number,
    }))
}

fn opens(name: impl Into<String>, value: f64, open: Option<Open>) -> MathInput {
    MathInput {
        open,
        ..input(name, num(value))
    }
}

fn row(cells: Vec<String>, open: Option<Open>) -> MathRow {
    MathRow { cells, open }
}

/// A row at the end of a table: its name, then sums under the last columns.
fn total(name: &str, columns: usize, sums: &[f64]) -> Vec<String> {
    let mut cells = vec![String::new(); columns - sums.len()];
    cells[0] = name.to_owned();
    cells.extend(sums.iter().map(|sum| num(*sum)));
    cells
}

fn names(columns: &[&str]) -> Vec<String> {
    columns.iter().map(|name| (*name).to_owned()).collect()
}

/// A number added to or taken from another, written with its sign.
fn plus(value: f64) -> String {
    if value < 0.0 {
        format!("− {}", num(-value))
    } else {
        format!("+ {}", num(value))
    }
}

/// A well in a table: its plate is named only where there are several.
fn well_name(results: &Results, well: &WellResult) -> String {
    let several = results
        .wells
        .iter()
        .any(|other| other.well.plate_id != well.well.plate_id);
    if several {
        format!("{} {}", well.well.plate_id, well.well.well)
    } else {
        well.well.well.clone()
    }
}

/// The math of a number of a bead line. `gmfi` opens the geometric mean of
/// each bead gate.
fn bead_math(curve: &BeadCurve, number: BeadNumber, r2_min: f64, gmfi: [Option<Open>; 4]) -> Math {
    let work = curve.work();
    let mut math = Math {
        title: format!(
            "{} of the bead line",
            match number {
                BeadNumber::Slope => "Slope",
                BeadNumber::Intercept => "Intercept",
                BeadNumber::R2 => "R²",
            }
        ),
        place: format!("Bead run {}", curve.bead_run),
        ..Math::default()
    };
    let line = "The line is log10(gMFI) = slope × log10(PE per bead) + intercept.";
    if number == BeadNumber::R2 {
        math.formula = "1 − sum of (y − line)² ÷ sum of (y − mean y)²".into();
        math.inputs.push(opens(
            "Slope",
            curve.slope,
            Some(open_bead(&curve.bead_run, "slope")),
        ));
        math.inputs.push(opens(
            "Intercept",
            curve.intercept,
            Some(open_bead(&curve.bead_run, "intercept")),
        ));
        math.tables.push(MathTable {
            title: "The four beads and the line".into(),
            about: "x is log10(PE per bead) and y is log10(gMFI). Line is slope × x + intercept. A bead opens to its gMFI.".into(),
            columns: names(&["Bead", "x", "y", "Line", "(y − line)²", "(y − mean y)²"]),
            rows: gmfi
                .into_iter()
                .enumerate()
                .map(|(k, open)| {
                    let (x, y) = (work.x[k], work.y[k]);
                    let cells = [
                        x,
                        y,
                        work.slope * x + work.intercept,
                        (y - work.slope * x - work.intercept).powi(2),
                        (y - work.mean_y).powi(2),
                    ];
                    let mut row = row(vec![BEAD_LABELS[k].to_owned()], open);
                    row.cells.extend(cells.map(num));
                    row
                })
                .collect(),
            totals: vec![total("Added up", 6, &[work.ss_res, work.ss_tot])],
        });
        math.tables.push(MathTable {
            title: "Each bead read back from the line".into(),
            about: "PE read back is 10 ^ ((log10(gMFI) − intercept) ÷ slope), the way a well's gMFI is read. Recovery is that ÷ the lot's PE per bead.".into(),
            columns: names(&["Bead", "gMFI", "PE read back", "PE of the lot", "Recovery"]),
            rows: (0..4)
                .map(|k| {
                    let back = 10f64.powf((work.y[k] - work.intercept) / work.slope);
                    let mut row = row(vec![BEAD_LABELS[k].to_owned()], None);
                    row.cells
                        .extend([curve.gmfi[k], back, curve.pe[k], curve.recovery[k]].map(num));
                    row
                })
                .collect(),
            totals: Vec::new(),
        });
        math.steps
            .push(step("Mean y", "the sum of the four y ÷ 4".into(), work.mean_y));
        math.steps.push(step(
            "",
            format!("1 − {} ÷ {}", num(work.ss_res), num(work.ss_tot)),
            curve.r2,
        ));
        math.result = Some(num(curve.r2));
        math.notes.push(format!(
            "Quality check: {}. It asks for an R² of at least {} and a recovery of 0.8 to 1.2 for every bead.",
            curve.qc,
            num(r2_min)
        ));
        math.notes.push(line.into());
        return math;
    }
    math.tables.push(MathTable {
        title: "The four beads".into(),
        about: "The lot's PE per bead and the gMFI measured in each bead gate. x is log10(PE per bead) and y is log10(gMFI). A bead opens to its gMFI.".into(),
        columns: names(&[
            "Bead",
            "PE per bead",
            "gMFI",
            "x",
            "y",
            "(x − mean x) × (y − mean y)",
            "(x − mean x)²",
        ]),
        rows: gmfi
            .into_iter()
            .enumerate()
            .map(|(k, open)| {
                let (x, y) = (work.x[k], work.y[k]);
                let cells = [
                    curve.pe[k],
                    curve.gmfi[k],
                    x,
                    y,
                    (x - work.mean_x) * (y - work.mean_y),
                    (x - work.mean_x).powi(2),
                ];
                let mut row = row(vec![BEAD_LABELS[k].to_owned()], open);
                row.cells.extend(cells.map(num));
                row
            })
            .collect(),
        totals: vec![total("Added up", 7, &[work.sxy, work.sxx])],
    });
    math.steps
        .push(step("Mean x", "the sum of the four x ÷ 4".into(), work.mean_x));
    math.steps
        .push(step("Mean y", "the sum of the four y ÷ 4".into(), work.mean_y));
    if number == BeadNumber::Slope {
        math.formula = "Sum of (x − mean x) × (y − mean y) ÷ sum of (x − mean x)²".into();
        math.steps.push(step(
            "Slope of the least squares line",
            format!("{} ÷ {}", num(work.sxy), num(work.sxx)),
            curve.slope,
        ));
        math.result = Some(num(curve.slope));
    } else {
        math.formula = "Mean y − slope × mean x".into();
        math.inputs.push(opens(
            "Slope",
            curve.slope,
            Some(open_bead(&curve.bead_run, "slope")),
        ));
        math.steps.push(step(
            "",
            format!(
                "{} − {} × {}",
                num(work.mean_y),
                arg(curve.slope),
                arg(work.mean_x)
            ),
            curve.intercept,
        ));
        math.result = Some(num(curve.intercept));
    }
    math.notes.push(line.into());
    math
}

/// The last number of a well that has a value.
fn furthest(result: &WellResult) -> WellNumber {
    if result.specific.is_some() {
        WellNumber::Specific
    } else if result.abc.is_some() {
        WellNumber::Abc
    } else if result.net_pe.is_some() {
        WellNumber::NetPe
    } else {
        WellNumber::Pe
    }
}

/// The math of a number of a well. `gmfi` opens its geometric mean.
fn well_math(results: &Results, work: &WellWork<'_>, asked: Option<WellNumber>, gmfi: Option<Open>) -> Math {
    let result = work.result;
    let well = &result.well;
    let number = asked.unwrap_or_else(|| furthest(result));
    let (title, formula, value) = match number {
        WellNumber::Pe => (
            "PE molecules per cell",
            "10 ^ ((log10(gMFI) − intercept) ÷ slope)",
            result.pe,
        ),
        WellNumber::NetPe => (
            "PE per cell above background",
            "PE per cell − PE per cell without antibody",
            result.net_pe,
        ),
        WellNumber::Abc => (
            "Antibodies bound per cell (ABC)",
            "(PE per cell − PE per cell without antibody) ÷ PE per antibody (F:P)",
            result.abc,
        ),
        WellNumber::Specific => (
            "Antibodies bound per cell, less the isotype's",
            "(PE per cell − PE per cell without antibody) ÷ PE per antibody (F:P) − the isotype's ABC at the same concentration",
            result.specific,
        ),
    };
    let what = match &well.reagent {
        Some(reagent) => format!("{reagent} at {} µg/mL", num(well.conc_ug_ml)),
        None => "no antibody".into(),
    };
    let mut place = vec![
        format!("{} {}", well.plate_id, well.well),
        well.cell_line.clone(),
        what,
    ];
    place.extend(result.sample.clone());
    let mut math = Math {
        title: title.into(),
        place: place.join(" · "),
        formula: formula.into(),
        result: value.map(num),
        ..Math::default()
    };
    match result.gmfi {
        Some(value) => math
            .inputs
            .push(opens("Geometric mean of PE (gMFI)", value, gmfi)),
        None => math.inputs.push(MathInput {
            name: "Geometric mean of PE (gMFI)".into(),
            value: None,
            open: None,
        }),
    }
    if let Some(curve) = work.curve {
        for (name, value, number) in [
            ("Slope", curve.slope, "slope"),
            ("Intercept", curve.intercept, "intercept"),
        ] {
            math.inputs.push(opens(
                format!("{name} of the bead line, bead run {}", curve.bead_run),
                value,
                Some(open_bead(&curve.bead_run, number)),
            ));
        }
    }
    if let (Some(curve), Some(gmfi), Some(pe)) = (work.curve, result.gmfi, result.pe) {
        let log = gmfi.log10();
        math.steps.push(step("", format!("log10({})", num(gmfi)), log));
        let power = (log - curve.intercept) / curve.slope;
        math.steps.push(step(
            "Read from the bead line",
            format!("({} {}) ÷ {}", num(log), plus(-curve.intercept), arg(curve.slope)),
            power,
        ));
        math.steps
            .push(step("PE per cell", format!("10 ^ {}", arg(power)), pe));
        if let (true, Some(net)) = (number >= WellNumber::NetPe, result.net_pe) {
            background(&mut math, results, work, pe, net);
        }
        if let (true, Some(net), Some(fp), Some(abc)) =
            (number >= WellNumber::Abc, result.net_pe, work.fp, result.abc)
        {
            math.inputs.push(input("PE per antibody (F:P)", num(fp)));
            math.steps.push(step(
                "Antibodies bound",
                format!("{} ÷ {}", num(net), arg(fp)),
                abc,
            ));
            if let (WellNumber::Specific, Some(isotype)) = (number, &work.isotype) {
                subtract_isotype(&mut math, results, isotype, well.conc_ug_ml, result);
            }
        }
    } else if result.gmfi.is_some_and(|gmfi| gmfi <= 0.0) {
        math.notes.push(
            "A gMFI that is not above 0 has no logarithm, so it cannot be read from the bead line.".into(),
        );
    }
    if math.result.is_none() {
        math.notes.push("This well has no such number.".into());
    }
    math.notes
        .extend(result.flags.iter().map(|flag| format!("Flagged: {flag}.")));
    math
}

/// Takes the no-antibody wells' PE from a well's.
fn background(math: &mut Math, results: &Results, work: &WellWork<'_>, pe: f64, net: f64) {
    let taken = work.result.blank_pe.unwrap_or(0.0);
    match work.blanks[..] {
        [] => {}
        [only] => math.inputs.push(opens(
            format!("PE per cell without antibody, well {}", well_name(results, only)),
            taken,
            Some(open_well(only, "pe")),
        )),
        _ => {
            math.tables.push(MathTable {
                title: "Wells without antibody".into(),
                about: "Their mean PE per cell is the background.".into(),
                columns: names(&["Well", "PE per cell"]),
                rows: work
                    .blanks
                    .iter()
                    .map(|blank| {
                        let cells = vec![well_name(results, blank), blank.pe.map(num).unwrap_or_default()];
                        row(cells, Some(open_well(blank, "pe")))
                    })
                    .collect(),
                totals: Vec::new(),
            });
            let sum: f64 = work.blanks.iter().filter_map(|blank| blank.pe).sum();
            math.steps.push(step(
                "Mean PE per cell without antibody",
                format!("{} ÷ {}", num(sum), work.blanks.len()),
                taken,
            ));
        }
    }
    math.steps.push(step(
        "Above background",
        format!("{} − {}", num(pe), arg(taken)),
        net,
    ));
}

/// Takes the isotype's ABC from a well's.
fn subtract_isotype(
    math: &mut Math,
    results: &Results,
    isotype: &flowgo_qfacs::IsotypeWork<'_>,
    conc: f64,
    result: &WellResult,
) {
    let (Some(abc), Some(iso_abc), Some(specific)) = (result.abc, result.iso_abc, result.specific) else {
        return;
    };
    let net = &isotype.net;
    math.inputs.push(input(
        if isotype.fp_borrowed {
            format!("PE per antibody (F:P) used for {}", isotype.name)
        } else {
            format!("PE per antibody (F:P) of {}", isotype.name)
        },
        num(isotype.fp),
    ));
    math.tables.push(MathTable {
        title: format!("Wells of {}", isotype.name),
        about: "The isotype's PE per cell above background. Wells at the same concentration are averaged."
            .into(),
        columns: names(&["Well", "Concentration, µg/mL", "PE above background"]),
        rows: isotype
            .wells
            .iter()
            .map(|well| {
                let cells = vec![
                    well_name(results, well),
                    num(well.well.conc_ug_ml),
                    well.net_pe.map(num).unwrap_or_default(),
                ];
                row(cells, Some(open_well(well, "net_pe")))
            })
            .collect(),
        totals: Vec::new(),
    });
    if net.low.0 == net.high.0 {
        math.steps.push(step(
            format!("{}'s PE above background", isotype.name),
            format!("the value at {} µg/mL, the nearest it has", num(net.low.0)),
            net.value,
        ));
    } else {
        math.steps.push(step(
            format!(
                "How far {} µg/mL lies from {} to {}, on a log scale",
                num(conc),
                num(net.low.0),
                num(net.high.0)
            ),
            format!(
                "(log10({c}) − log10({a})) ÷ (log10({b}) − log10({a}))",
                c = num(conc),
                a = num(net.low.0),
                b = num(net.high.0)
            ),
            net.share,
        ));
        math.steps.push(step(
            format!("{}'s PE above background there", isotype.name),
            format!(
                "{} + {} × ({} − {})",
                num(net.low.1),
                num(net.share),
                num(net.high.1),
                arg(net.low.1)
            ),
            net.value,
        ));
    }
    math.steps.push(step(
        format!("{}'s ABC", isotype.name),
        format!("{} ÷ {}", num(net.value), arg(isotype.fp)),
        iso_abc,
    ));
    math.steps.push(step(
        "Less the isotype's",
        format!("{} − {}", num(abc), arg(iso_abc)),
        specific,
    ));
}

/// What y of a fit's points is.
fn y_of(model: Model) -> &'static str {
    match model {
        Model::Isotype => "y is the well's ABC less the isotype's",
        Model::Ns => "y is the well's ABC, with no isotype taken off",
    }
}

fn curve_of(model: Model) -> &'static str {
    match model {
        Model::Isotype => "Bmax × f",
        Model::Ns => "Bmax × f + NS × C",
    }
}

/// The writer of a fit's math.
struct Fit<'a> {
    results: &'a Results,
    row: &'a FitRow,
    work: &'a FitRowWork<'a>,
    fit: &'a FitWork,
}

impl Fit<'_> {
    /// One row for each point: the well, C, y, f and what `more` gives of the
    /// point, with the sums of the last columns.
    fn points(
        &self,
        title: &str,
        about: String,
        more: &[&str],
        cells: impl Fn(usize, f64, f64, f64) -> Vec<f64>,
        sums: &[f64],
    ) -> MathTable {
        let mut columns = names(&["Well", "C, µg/mL", "y", "f"]);
        columns.extend(names(more));
        let number = match self.row.model {
            Model::Isotype => "specific",
            Model::Ns => "abc",
        };
        MathTable {
            title: title.into(),
            about: format!(
                "C is the antibody's concentration and {}. f = C ÷ (Kd + C). {about} A well opens to its y.",
                y_of(self.row.model)
            ),
            rows: self
                .row
                .points
                .iter()
                .enumerate()
                .map(|(k, (c, y))| {
                    let well = self.work.wells.get(k);
                    let f = self.fit.share[k];
                    let mut row = row(
                        vec![well.map(|w| well_name(self.results, w)).unwrap_or_default()],
                        well.map(|w| open_well(w, number)),
                    );
                    row.cells.extend([*c, *y, f].map(num));
                    row.cells.extend(cells(k, *c, *y, f).into_iter().map(num));
                    row
                })
                .collect(),
            totals: vec![total("Added up", columns.len(), sums)],
            columns,
        }
    }

    /// The points against the curve.
    fn distances(&self, with_mean: bool) -> MathTable {
        let mut more = vec!["Curve", "(y − curve)²"];
        let mut sums = vec![self.fit.sse];
        if with_mean {
            more.push("(y − mean y)²");
            sums.push(self.fit.sst);
        }
        self.points(
            "The points and the curve",
            format!("The curve is {}.", curve_of(self.row.model)),
            &more,
            |k, _, y, _| {
                let curve = self.fit.curve[k];
                let mut cells = vec![curve, (y - curve).powi(2)];
                if with_mean {
                    cells.push((y - self.fit.mean).powi(2));
                }
                cells
            },
            &sums,
        )
    }

    fn input(&self, name: &str, value: Option<f64>, number: &str) -> Option<MathInput> {
        value.map(|value| opens(name, value, Some(open_fit(self.row, self.row.model, number))))
    }

    /// The standard error and t behind a 95% interval, in words.
    fn interval(&self, name: &str, interval: Option<(f64, f64)>, se: Option<f64>) -> Option<String> {
        let ((low, high), se) = (interval?, se?);
        Some(format!(
            "95% interval: {} to {}. That is {name} ± {} × its standard error {}{}. The standard error comes from how steeply the curve changes with {name} at the points, and how far the points are from the curve.",
            num(low),
            num(high),
            num(self.fit.t),
            num(se),
            if name == "Bmax" { "" } else { ", and never below 0" },
        ))
    }

    /// Bmax or NS from the points at the fitted Kd.
    fn linear(&self, math: &mut Math, number: FitNumber) {
        math.inputs.extend(self.input("Kd, µg/mL", self.row.fit.kd, "kd"));
        let (bmax, ns) = (self.row.fit.bmax.unwrap_or(0.0), self.row.fit.ns.unwrap_or(0.0));
        let wants_bmax = number == FitNumber::Bmax;
        let title = "The products that are added up";
        match self.fit.linear {
            LinearWork::OneSite { yf, ff } => {
                math.formula = "Sum of y × f ÷ sum of f²: the Bmax whose curve Bmax × f comes closest to the points (least squares)".into();
                math.tables.push(self.points(
                    title,
                    String::new(),
                    &["y × f", "f²"],
                    |_, _, y, f| vec![y * f, f * f],
                    &[yf, ff],
                ));
                math.steps
                    .push(step("Bmax", format!("{} ÷ {}", num(yf), num(ff)), yf / ff));
                if yf / ff < 0.0 {
                    math.steps.push(step(
                        "Never below 0",
                        format!("the larger of {} and 0", num(yf / ff)),
                        bmax,
                    ));
                }
            }
            LinearWork::Total {
                ff,
                fc,
                cc,
                yf,
                yc,
                free,
            } => {
                math.formula = if wants_bmax {
                    "(Σyf × ΣC² − ΣyC × ΣfC) ÷ (Σf² × ΣC² − ΣfC²): with NS, the pair whose curve Bmax × f + NS × C comes closest to the points (least squares)"
                } else {
                    "(ΣyC × Σf² − Σyf × ΣfC) ÷ (Σf² × ΣC² − ΣfC²): with Bmax, the pair whose curve Bmax × f + NS × C comes closest to the points (least squares)"
                }
                .into();
                math.tables.push(self.points(
                    title,
                    "NS is the binding that never fills up, per µg/mL.".into(),
                    &["y × f", "y × C", "f²", "f × C", "C²"],
                    |_, c, y, f| vec![y * f, y * c, f * f, f * c, c * c],
                    &[yf, yc, ff, fc, cc],
                ));
                if free {
                    let divisor = ff * cc - fc * fc;
                    math.steps.push(step(
                        "What both are divided by",
                        format!("{} × {} − {}²", num(ff), num(cc), num(fc)),
                        divisor,
                    ));
                    let (name, a, b, c, d, value) = if wants_bmax {
                        ("Bmax", yf, cc, yc, fc, bmax)
                    } else {
                        ("NS", yc, ff, yf, fc, ns)
                    };
                    math.steps.push(step(
                        name,
                        format!(
                            "({} × {} − {} × {}) ÷ {}",
                            num(a),
                            num(b),
                            arg(c),
                            num(d),
                            arg(divisor)
                        ),
                        value,
                    ));
                } else {
                    // One of the two is held at 0, and the other is fitted alone.
                    let (name, value, top, bottom, other) = if wants_bmax {
                        ("Bmax", bmax, yf, ff, "NS")
                    } else {
                        ("NS", ns, yc, cc, "Bmax")
                    };
                    if value > 0.0 {
                        math.steps.push(step(
                            format!("{name} alone, with {other} held at 0"),
                            format!("{} ÷ {}", num(top), num(bottom)),
                            value,
                        ));
                    } else {
                        math.steps
                            .push(step("Never below 0", format!("{name} held at 0"), value));
                    }
                    math.notes.push(
                        "Neither Bmax nor NS may be below 0. The best pair would have had one below 0, so that one is held at 0 and the other is fitted alone."
                            .into(),
                    );
                }
            }
        }
        let fit = &self.row.fit;
        if wants_bmax {
            math.result = fit.bmax.map(num);
            math.notes.extend(self.interval("Bmax", fit.bmax_ci, fit.bmax_se));
        } else {
            math.result = fit.ns.map(num);
            math.notes.extend(self.interval("NS", fit.ns_ci, fit.ns_se));
        }
    }

    fn kd(&self, math: &mut Math) {
        let fit = &self.row.fit;
        let ns = self.row.model == Model::Ns;
        let both = if ns { "Bmax and NS" } else { "Bmax" };
        math.formula = format!(
            "The Kd whose curve {} comes closest to the points: the smallest sum of (y − curve)²",
            curve_of(self.row.model)
        );
        math.inputs
            .extend(self.input("Bmax at this Kd", fit.bmax, "bmax"));
        if ns {
            math.inputs.extend(self.input("NS at this Kd", fit.ns, "ns"));
        }
        math.tables.push(self.distances(false));
        let mut columns = names(&["Kd, µg/mL", "Best Bmax"]);
        columns.extend(ns.then(|| "Best NS".to_owned()));
        columns.push("Sum of (y − curve)²".into());
        math.tables.push(MathTable {
            title: "Other Kds".into(),
            about: format!(
                "The fitted Kd in the middle, with others near it. At any Kd the best {both} follow{} from the points; what is left over says how good that Kd is.",
                if ns { "" } else { "s" }
            ),
            columns,
            rows: self
                .fit
                .tried
                .iter()
                .map(|tried| {
                    let mut cells = vec![num(tried.kd), num(tried.bmax)];
                    cells.extend(ns.then(|| num(tried.ns)));
                    cells.push(num(tried.sse));
                    row(cells, None)
                })
                .collect(),
            totals: Vec::new(),
        });
        if let Some(kd) = fit.kd {
            math.steps.push(step(
                "Found by trying, not by a formula",
                "the smallest sum over 241 Kds from 1/10,000 of the top concentration to 100 times it, then searched between the best one's neighbours".into(),
                kd,
            ));
            math.result = Some(num(kd));
            math.notes.push(format!(
                "In nM: {} µg/mL × 1000 ÷ {} kDa = {}.",
                num(kd),
                num(self.work.mw_kda),
                num(kd * 1000.0 / self.work.mw_kda)
            ));
        }
        if fit.at_bound {
            math.notes.push(
                "This Kd is at the end of the range that is searched, so one outside it could fit better."
                    .into(),
            );
        }
        math.notes.extend(self.interval("Kd", fit.kd_ci, fit.kd_se));
    }

    fn r2(&self, math: &mut Math) {
        let fit = &self.row.fit;
        math.formula = "1 − sum of (y − curve)² ÷ sum of (y − mean y)²".into();
        math.inputs.extend(self.input("Bmax", fit.bmax, "bmax"));
        math.inputs.extend(self.input("Kd, µg/mL", fit.kd, "kd"));
        math.inputs.extend(self.input("NS", fit.ns, "ns"));
        math.tables.push(self.distances(true));
        let sum: f64 = self.row.points.iter().map(|(_, y)| y).sum();
        math.steps.push(step(
            "Mean y",
            format!("{} ÷ {}", num(sum), self.row.points.len()),
            self.fit.mean,
        ));
        match fit.r2 {
            Some(r2) => {
                math.steps.push(step(
                    "",
                    format!("1 − {} ÷ {}", num(self.fit.sse), num(self.fit.sst)),
                    r2,
                ));
                math.result = Some(num(r2));
            }
            None => math
                .notes
                .push("Every y is the same, so there is no spread to compare with.".into()),
        }
    }

    /// Why the fit is not determined, with the interval that decides it.
    fn not_determined(&self, math: &mut Math) {
        let fit = &self.row.fit;
        for why in &self.fit.nd {
            math.notes.push(match why {
                NdReason::NoBmax => "Not determined (ND): the best Bmax is 0.".into(),
                NdReason::NoSignal => "Not determined (ND): no point is above 0.".into(),
                NdReason::WorseThanMean => {
                    "Not determined (ND): R² is below 0, so the mean of the points fits better than the curve.".into()
                }
                NdReason::IntervalReachesZero => {
                    if let (Some(bmax), Some(se), Some((low, _))) = (fit.bmax, fit.bmax_se, fit.bmax_ci) {
                        math.steps.push(step(
                            "Lower end of the 95% interval of Bmax",
                            format!("{} − {} × {}", num(bmax), num(self.fit.t), num(se)),
                            low,
                        ));
                    }
                    "Not determined (ND): the 95% interval of Bmax reaches 0, so there may be no binding at all."
                        .into()
                }
            });
        }
    }
}

/// The math of a number of a fit.
fn fit_math(results: &Results, row: &FitRow, work: &FitRowWork<'_>, number: FitNumber) -> Math {
    let mut math = Math {
        title: match number {
            FitNumber::Antigens => "Antigens per cell",
            FitNumber::Bmax => "Bmax",
            FitNumber::Ns => "Non-specific binding per µg/mL (NS)",
            FitNumber::Kd => "Kd, µg/mL",
            FitNumber::R2 => "R² of the fit",
            FitNumber::NsVsIso => "NS fit ÷ isotype subtracted",
        }
        .into(),
        place: match number {
            FitNumber::NsVsIso => format!("{} · {}", row.cell_line, row.reagent),
            _ => format!("{} · {} · {}", row.cell_line, row.reagent, row.model.label()),
        },
        ..Math::default()
    };
    if number == FitNumber::NsVsIso {
        math.formula =
            "Antigens per cell of the NS fit ÷ antigens per cell with the isotype subtracted".into();
        let of = |model| {
            results
                .fit(&row.cell_line, &row.reagent, model)
                .and_then(|f| f.antigens)
        };
        if let (Some(ns), Some(iso), Some(ratio)) = (of(Model::Ns), of(Model::Isotype), row.ns_vs_iso) {
            for (name, value, model) in [
                ("Antigens per cell, NS fit", ns, Model::Ns),
                ("Antigens per cell, isotype subtracted", iso, Model::Isotype),
            ] {
                math.inputs
                    .push(opens(name, value, Some(open_fit(row, model, "antigens"))));
            }
            math.steps
                .push(step("", format!("{} ÷ {}", num(ns), num(iso)), ratio));
            math.result = Some(num(ratio));
        } else {
            math.notes.push("One of the two fits gives no value.".into());
        }
        return math;
    }
    let written = work.fit.as_ref().map(|fit| Fit {
        results,
        row,
        work,
        fit,
    });
    match (&written, number) {
        (_, FitNumber::Antigens) => {
            math.formula = "Bmax × antigens per antibody (valency)".into();
            if let Some(fit) = &written {
                math.inputs.extend(fit.input("Bmax", row.fit.bmax, "bmax"));
            }
            math.inputs
                .push(input("Antigens per antibody (valency)", num(work.valency)));
            if let (Some(antigens), Some(bmax)) = (row.antigens, row.fit.bmax) {
                math.steps.push(step(
                    "",
                    format!("{} × {}", num(bmax), num(work.valency)),
                    antigens,
                ));
                math.result = Some(num(antigens));
                if sig3(antigens) != antigens {
                    math.steps.push(step(
                        "To three significant figures, as the screen shows it",
                        format!("{} rounded", num(antigens)),
                        sig3(antigens),
                    ));
                }
            }
            if work.valency_assumed {
                math.notes
                    .push("The setup gives no valency, so 1 is used.".into());
            }
        }
        (Some(fit), FitNumber::Bmax | FitNumber::Ns) if number == FitNumber::Bmax || row.fit.ns.is_some() => {
            fit.linear(&mut math, number);
        }
        (Some(fit), FitNumber::Kd) => fit.kd(&mut math),
        (Some(fit), FitNumber::R2) => fit.r2(&mut math),
        (Some(_), _) => math.notes.push("This fit has no NS term.".into()),
        (None, _) => {}
    }
    match &written {
        Some(fit) if row.fit.nd && number == FitNumber::Antigens => fit.not_determined(&mut math),
        Some(_) if row.fit.nd => math.notes.push(
            "This fit counts as not determined (ND). The math of its antigens per cell says why.".into(),
        ),
        Some(_) => {}
        None => math.notes.push(format!(
            "The fit needs at least {} points and has {}, so nothing was fitted.",
            if row.model == Model::Ns { 5 } else { 4 },
            row.points.len()
        )),
    }
    if number == FitNumber::Antigens {
        math.notes
            .extend(row.flags.iter().map(|flag| format!("Flagged: {flag}.")));
    }
    math
}

impl Session {
    /// The math behind one number of the last qFACS run.
    pub fn qfacs_math(&self, arguments: &QfacsMathArgs) -> Result<Math, AppError> {
        let run = self.last_qfacs()?;
        let setup = &run.config.setup;
        let results = &run.reply.results;
        let mut math = match arguments {
            QfacsMathArgs::Bead { bead_run, number } => {
                let curve = results
                    .bead(bead_run)
                    .ok_or_else(|| AppError::not_found(format!("The run has no bead curve {bead_run}.")))?;
                let source = run.config.beads.iter().find(|b| b.bead_run == *bead_run);
                let gmfi = [0, 1, 2, 3].map(|k| {
                    let gate = &source?.gates[k];
                    self.qfacs_gmfi(&run, gate, |u| u.used == "beads" && u.plate == *bead_run)
                });
                bead_math(curve, *number, results.settings.bead_r2_min, gmfi)
            }
            QfacsMathArgs::Well { plate, well, number } => {
                let work = well_work(setup, results, plate, well)
                    .ok_or_else(|| AppError::not_found(format!("The run has no well {plate} {well}.")))?;
                let gmfi = self.qfacs_gmfi(&run, setup.experiment.live_gate.trim(), |u| {
                    u.used == "used" && u.plate == *plate && u.well.as_deref() == Some(well)
                });
                well_math(results, &work, *number, gmfi)
            }
            QfacsMathArgs::Fit {
                cell_line,
                reagent,
                model,
                number,
            } => {
                let row = results.fit(cell_line, reagent, *model).ok_or_else(|| {
                    AppError::not_found(format!("The run has no such fit of {reagent} on {cell_line}."))
                })?;
                fit_math(results, row, &fit_row_work(setup, results, row), *number)
            }
        };
        let revision = self.lock().as_ref().map(|open| open.file.revision());
        if revision != Some(run.revision) {
            math.notes.insert(0, "The workspace has changed since this run. The math is of the numbers as they were; run the analysis again to bring them up to date.".into());
        }
        Ok(math)
    }

    /// How to see the math of a gMFI of the run: the geometric mean of the PE
    /// parameter in `gate` of the sample that `used` picks. Nothing when the
    /// sample or the gate is gone.
    fn qfacs_gmfi(
        &self,
        run: &LastRun,
        gate: &str,
        used: impl Fn(&crate::qfacs::SampleUse) -> bool,
    ) -> Option<Open> {
        let id = run.reply.samples.iter().find(|u| used(u))?.sample;
        let sample = self.sampled(id).ok()?;
        Some(Open {
            command: "math.stat",
            args: json!({
                "sample": id,
                "population": find_population(&sample, gate).ok()?.0,
                "stat": "geometric_mean",
                "parameter": sample.position(run.config.setup.experiment.pe_parameter.trim())?,
            }),
        })
    }
}

#[cfg(test)]
mod tests {
    use flowgo_analysis::Formula;
    use flowgo_qfacs::{Measurements, Setup, analyze};

    use super::*;

    /// The made-up plate the engine is checked on.
    fn plate() -> (Setup, Measurements) {
        let text = include_str!("../../flowgo-qfacs/tests/data/synthetic.json");
        let case: Value = serde_json::from_str(text).unwrap();
        (
            serde_json::from_value(case["setup"].clone()).unwrap(),
            serde_json::from_value(case["data"].clone()).unwrap(),
        )
    }

    fn math(setup: &Setup, results: &Results, arguments: &QfacsMathArgs) -> Math {
        match arguments {
            QfacsMathArgs::Bead { bead_run, number } => bead_math(
                results.bead(bead_run).unwrap(),
                *number,
                0.98,
                [const { None }; 4],
            ),
            QfacsMathArgs::Well { plate, well, number } => {
                let work = well_work(setup, results, plate, well).unwrap();
                well_math(results, &work, *number, None)
            }
            QfacsMathArgs::Fit {
                cell_line,
                reagent,
                model,
                number,
            } => {
                let row = results.fit(cell_line, reagent, *model).unwrap();
                fit_math(results, row, &fit_row_work(setup, results, row), *number)
            }
        }
    }

    /// A calculation redone from its text alone, or nothing when it is in words.
    fn redone(text: &str) -> Option<f64> {
        let mut text = text.to_owned();
        for (sign, plain) in [
            ("×", "*"),
            ("÷", "/"),
            ("−", "-"),
            ("²", "^2"),
            ("log10(", "log("),
        ] {
            text = text.replace(sign, plain);
        }
        let formula = Formula::parse(&format!("{text} + 0 * [x]")).ok()?;
        Some(formula.bind(&["x".to_owned()]).unwrap().work(&[0.0]).value)
    }

    /// The steps can be redone, the last gives `value`, and everything that
    /// opens gives the number it stands behind. Counts the steps redone.
    fn check(setup: &Setup, results: &Results, math: &Math, value: Option<f64>) -> usize {
        let what = format!("{} of {}", math.title, math.place);
        assert_eq!(math.result, value.map(num), "{what}");
        let mut count = 0;
        for step in &math.steps {
            let result: f64 = step.result.as_ref().unwrap().parse().unwrap();
            if let Some(again) = redone(&step.math) {
                assert!(
                    (again - result).abs() <= 1e-9 * result.abs().max(1.0),
                    "{what}: {} gives {again}, not {result}",
                    step.math
                );
                count += 1;
            }
        }
        if value.is_some() {
            let last = math.steps.last().unwrap().result.as_ref().unwrap();
            let shown = value.map(|v| num(sig3(v)));
            assert!(
                Some(last) == math.result.as_ref() || Some(last) == shown.as_ref(),
                "{what}"
            );
        }
        for input in &math.inputs {
            if let Some(open) = &input.open {
                let arguments = serde_json::from_value(open.args.clone()).unwrap();
                let opened = super::tests::math(setup, results, &arguments);
                assert_eq!(opened.result, input.value, "{what}: {}", input.name);
            }
        }
        for table in &math.tables {
            for row in &table.rows {
                assert_eq!(row.cells.len(), table.columns.len(), "{what}");
                if let Some(open) = &row.open {
                    let arguments = serde_json::from_value(open.args.clone()).unwrap();
                    let opened = super::tests::math(setup, results, &arguments).result.unwrap();
                    assert!(row.cells.contains(&opened), "{what}: {:?}", row.cells);
                }
            }
            for total in &table.totals {
                assert_eq!(total.len(), table.columns.len(), "{what}");
                for (at, sum) in total
                    .iter()
                    .enumerate()
                    .skip(1)
                    .filter(|(_, sum)| !sum.is_empty())
                {
                    let sum: f64 = sum.parse().unwrap();
                    let cells = table.rows.iter().map(|row| row.cells[at].parse::<f64>().unwrap());
                    let again: f64 = cells.sum();
                    assert!(
                        (again - sum).abs() <= 1e-9 * sum.abs().max(1.0),
                        "{what}: {again} {sum}"
                    );
                }
            }
        }
        count
    }

    /// Checks every number of a run. Gives how many steps were redone.
    fn check_all(setup: &Setup, results: &Results) -> usize {
        let mut count = 0;
        for curve in &results.beads {
            for (number, value) in [
                (BeadNumber::Slope, curve.slope),
                (BeadNumber::Intercept, curve.intercept),
                (BeadNumber::R2, curve.r2),
            ] {
                let math = bead_math(curve, number, 0.98, [const { None }; 4]);
                count += check(setup, results, &math, Some(value));
            }
        }
        for result in &results.wells {
            let work = well_work(setup, results, &result.well.plate_id, &result.well.well).unwrap();
            for (number, value) in [
                (WellNumber::Pe, result.pe),
                (WellNumber::NetPe, result.net_pe),
                (WellNumber::Abc, result.abc),
                (WellNumber::Specific, result.specific),
            ] {
                let math = well_math(results, &work, Some(number), None);
                count += check(setup, results, &math, value);
            }
        }
        for row in &results.fits {
            let work = fit_row_work(setup, results, row);
            for (number, value) in [
                (FitNumber::Antigens, row.antigens),
                (FitNumber::Bmax, row.fit.bmax),
                (FitNumber::Ns, row.fit.ns),
                (FitNumber::Kd, row.fit.kd),
                (FitNumber::R2, row.fit.r2),
                (FitNumber::NsVsIso, row.ns_vs_iso),
            ] {
                let math = fit_math(results, row, &work, number);
                count += check(setup, results, &math, value);
            }
            // No Kd near the fitted one leaves less over.
            if let Some(fit) = work.fit.as_ref().filter(|_| !row.fit.at_bound) {
                assert_eq!(Some(fit.tried[2].kd), row.fit.kd);
                assert_eq!(Some(fit.tried[2].bmax), row.fit.bmax);
                let least = fit.tried[2].sse;
                assert!(fit.tried.iter().all(|t| t.sse >= least * (1.0 - 1e-9)));
            }
        }
        count
    }

    #[test]
    fn every_number_of_a_run_is_redone_from_its_steps() {
        let (setup, data) = plate();
        let results = analyze(&setup, &data);
        assert!(results.fits.iter().any(|f| f.antigens.is_some()));
        assert!(check_all(&setup, &results) > 300);
    }

    #[test]
    fn what_was_assumed_or_left_out_is_said() {
        let (mut setup, mut data) = plate();
        for reagent in &mut setup.reagents {
            (reagent.fp_ratio, reagent.valency) = (None, None);
        }
        // A second set of no-antibody wells, and one row without any.
        for (at, line) in setup.layout.iter_mut().enumerate() {
            if at == 0 {
                line.blank_cols.clear();
            }
        }
        // Every other well of the first row reads 0, and has no logarithm.
        let row = setup.layout[0].row.clone();
        for well in data
            .wells
            .iter_mut()
            .filter(|w| w.well.starts_with(&row))
            .step_by(2)
        {
            well.gmfi = Some(0.0);
        }
        let results = analyze(&setup, &data);
        check_all(&setup, &results);
        let all: Vec<String> = results
            .wells
            .iter()
            .map(|r| {
                let work = well_work(&setup, &results, &r.well.plate_id, &r.well.well).unwrap();
                format!("{:?}", well_math(&results, &work, None, None))
            })
            .collect();
        for said in ["F/P assumed 1", "no logarithm", "F:P) used for"] {
            assert!(all.iter().any(|text| text.contains(said)), "{said}");
        }
    }

    #[test]
    fn a_fit_without_an_answer_says_why() {
        let (setup, mut data) = plate();
        // Every well the same: nothing binds.
        for (at, well) in data.wells.iter_mut().enumerate() {
            well.gmfi = Some(500.0 + (at % 3) as f64);
        }
        let results = analyze(&setup, &data);
        check_all(&setup, &results);
        let row = results.fits.iter().find(|row| row.fit.nd).unwrap();
        let written = fit_math(
            &results,
            row,
            &fit_row_work(&setup, &results, row),
            FitNumber::Antigens,
        );
        assert_eq!(written.result, None);
        assert!(
            written
                .notes
                .iter()
                .any(|note| note.starts_with("Not determined (ND):"))
        );

        // Too few points to fit.
        data.wells.truncate(3);
        let results = analyze(&setup, &data);
        check_all(&setup, &results);
        let row = &results.fits[0];
        let written = fit_math(
            &results,
            row,
            &fit_row_work(&setup, &results, row),
            FitNumber::Antigens,
        );
        assert!(
            written
                .notes
                .iter()
                .any(|note| note.contains("so nothing was fitted"))
        );
    }
}
