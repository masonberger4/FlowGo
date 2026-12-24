//! The math behind the LEGENDplex screen's numbers (`math.legendplex`): a
//! bead's median, the standard curve, a well read back from it, the limits
//! from the blank and the mean of a sample's replicates.
//!
//! The numbers are those of the last run, which are the ones on the screen,
//! even when the workspace has changed since. `flowgo-legendplex` gives the
//! working (`analyte_work`, `sample_work`, `Curve::read`).

use flowgo_legendplex::{
    AnalyteWork, BeadGates, BeadSet, Curve, FitWork, Flag, LOWEST_MFI, LimitWork, Middle, Model, ModelChoice,
    ReadBack, SD_LIMIT, SampleWork, Setup, WellResult, analyte_work, middle, sample_work,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::AppError;
use crate::gating::StatSpec;
use crate::legendplex::{BeadSource, Channels, LastRun};
use crate::math::{
    CHANGED_SINCE, Math, MathInput, MathTable, Open, StatMathArgs, arg, input, names, num, opens, plus, row,
    step, total,
};
use crate::qfacs::find_population;
use crate::session::Session;

/// The arguments of `math.legendplex`: one number of the last run.
#[derive(Debug, Deserialize)]
#[serde(tag = "of", rename_all = "snake_case")]
pub enum LegendplexMathArgs {
    /// A number of a sample, over its replicates.
    Sample {
        /// The analyte.
        analyte: String,
        /// The sample.
        sample: String,
        /// Which number, or nothing for the one the screen shows.
        #[serde(default)]
        number: Option<SampleNumber>,
    },
    /// A number of a well.
    Well {
        /// The analyte.
        analyte: String,
        /// The well, such as A1.
        well: String,
        /// The sample it holds, or its standard level, such as C3.
        sample: String,
        /// Which number.
        number: WellNumber,
    },
    /// A number of a standard curve.
    Curve {
        /// The analyte.
        analyte: String,
        /// Which number.
        number: CurveNumber,
    },
    /// The limit of detection, in the assay well.
    Lod {
        /// The analyte.
        analyte: String,
    },
    /// The limit of quantification, in the assay well.
    Loq {
        /// The analyte.
        analyte: String,
    },
    /// How well a standard level reads back from the curve.
    Standard {
        /// The analyte.
        analyte: String,
        /// The level; 0 is the blank.
        level: u8,
    },
}

/// A number of a sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SampleNumber {
    /// The mean of its replicates.
    Mean,
    /// The CV of its replicates.
    Cv,
    /// The limit of detection times its dilution.
    Lod,
}

/// A number of a well.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WellNumber {
    /// The median of the reporter over the analyte's beads.
    Mfi,
    /// The concentration in the assay well.
    Concentration,
    /// That times the sample's dilution.
    Final,
}

/// A number of a curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CurveNumber {
    /// The curve as a whole: its equation.
    Curve,
    /// The MFI at no concentration.
    A,
    /// The slope.
    B,
    /// The concentration at the bend.
    C,
    /// The MFI at endless concentration.
    D,
    /// The asymmetry.
    G,
    /// R².
    R2,
    /// The p of the F-test of 5PL against 4PL.
    FTestP,
}

fn command(args: Value) -> Open {
    Open {
        command: "math.legendplex",
        args,
    }
}

fn open_well(well: &str, sample: &str, analyte: &str, number: &str) -> Open {
    command(json!({ "of": "well", "analyte": analyte, "well": well, "sample": sample, "number": number }))
}

fn open_curve(analyte: &str, number: &str) -> Open {
    command(json!({ "of": "curve", "analyte": analyte, "number": number }))
}

fn open_limit(analyte: &str, of: &str) -> Open {
    command(json!({ "of": of, "analyte": analyte }))
}

fn open_sample(analyte: &str, sample: &str, number: &str) -> Open {
    command(json!({ "of": "sample", "analyte": analyte, "sample": sample, "number": number }))
}

/// A number, or nothing when it is not finite.
fn known(value: f64) -> Option<String> {
    value.is_finite().then(|| num(value))
}

fn beads(count: usize) -> String {
    if count == 1 {
        "1 bead".into()
    } else {
        format!("{count} beads")
    }
}

/// The five numbers of a curve in an equation, with their values.
fn equation(curve: &Curve) -> String {
    let slope = format!("1 + (x ÷ {}) ^ {}", arg(curve.c), arg(curve.b));
    let below = match curve.model {
        Model::FourPl => format!("({slope})"),
        Model::FivePl => format!("({slope}) ^ {}", arg(curve.g)),
    };
    format!(
        "y = {} + ({} − {}) ÷ {below}",
        num(curve.d),
        num(curve.a),
        arg(curve.d)
    )
}

fn curve_formula(model: Model) -> &'static str {
    match model {
        Model::FourPl => "y = d + (a − d) ÷ (1 + (x ÷ c) ^ b)",
        Model::FivePl => "y = d + (a − d) ÷ (1 + (x ÷ c) ^ b) ^ g",
    }
}

/// The curve solved for the concentration.
fn read_formula(model: Model) -> &'static str {
    match model {
        Model::FourPl => "c × ((a − d) ÷ (y − d) − 1) ^ (1 ÷ b)",
        Model::FivePl => "c × (((a − d) ÷ (y − d)) ^ (1 ÷ g) − 1) ^ (1 ÷ b)",
    }
}

fn model_name(model: Model) -> &'static str {
    match model {
        Model::FourPl => "4PL",
        Model::FivePl => "5PL",
    }
}

/// The numbers of the curve as inputs, each opening to the fit.
fn curve_inputs(math: &mut Math, analyte: &str, curve: &Curve) {
    for (name, value, number) in [
        ("a, the curve's MFI at no concentration", curve.a, "a"),
        ("b, its slope", curve.b, "b"),
        ("c, the concentration at its bend", curve.c, "c"),
        ("d, its MFI at endless concentration", curve.d, "d"),
        ("g, its asymmetry", curve.g, "g"),
    ] {
        if number != "g" || curve.model == Model::FivePl {
            math.inputs
                .push(opens(name, value, Some(open_curve(analyte, number))));
        }
    }
}

/// The steps from an MFI, called y, to its concentration on the curve.
fn read_steps(math: &mut Math, curve: &Curve, y: f64, read: &ReadBack) {
    math.steps.push(step(
        "(a − d) ÷ (y − d)",
        format!(
            "({} − {}) ÷ ({} − {})",
            num(curve.a),
            arg(curve.d),
            num(y),
            arg(curve.d)
        ),
        read.ratio,
    ));
    if curve.model == Model::FivePl {
        math.steps.push(step(
            "To the power 1 ÷ g",
            format!("{} ^ (1 ÷ {})", num(read.ratio), arg(curve.g)),
            read.root,
        ));
    }
    math.steps
        .push(step("Less 1", format!("{} − 1", num(read.root)), read.above_one));
    if read.above_one > 0.0 {
        math.steps.push(step(
            "To the power 1 ÷ b",
            format!("{} ^ (1 ÷ {})", num(read.above_one), arg(curve.b)),
            read.power,
        ));
    } else {
        math.steps.push(step(
            "Not above 0, so it counts as 0",
            format!("the larger of {} and 0", num(read.above_one)),
            0.0,
        ));
    }
    if let Some(concentration) = read.concentration {
        math.steps.push(step(
            "Concentration in the assay well",
            format!("{} × {}", num(curve.c), num(read.power)),
            concentration,
        ));
    } else {
        math.notes
            .push("The concentration is too large to be a number.".into());
    }
}

/// Why an MFI cannot be read from the curve.
fn off_the_curve(curve: &Curve, y: f64) -> String {
    let (low, high) = (curve.a.min(curve.d), curve.a.max(curve.d));
    if y >= high {
        format!(
            "An MFI of {} is at or above the highest the curve goes, {}, so no concentration gives it.",
            num(y),
            num(high)
        )
    } else {
        format!(
            "An MFI of {} is at or below the lowest the curve goes, {}, so no concentration gives it.",
            num(y),
            num(low)
        )
    }
}

const FEW_STANDARDS: &str =
    "There is no curve: it needs standards at four levels above the blank or more, with beads.";

/// Writes the math of one analyte of a run.
struct Writer<'a> {
    setup: &'a Setup,
    work: &'a AnalyteWork<'a>,
}

impl Writer<'_> {
    fn name(&self) -> &str {
        &self.work.analyte.name
    }

    fn units(&self) -> &str {
        &self.work.result.units
    }

    /// What the flags of a number mean, with the values that raised them.
    fn flags(&self, math: &mut Math, flags: &[Flag], count: Option<usize>, cv: Option<f64>) {
        let (settings, result, units) = (&self.setup.settings, self.work.result, self.units());
        for flag in flags {
            let text = match flag {
                Flag::NoData => "no beads of this analyte were measured".into(),
                Flag::NoCurve => "this analyte has no standard curve".into(),
                Flag::LowBeadCount => match count {
                    Some(count) => format!(
                        "{}, fewer than the {} asked for",
                        beads(count),
                        settings.min_beads
                    ),
                    None => format!("a well has fewer beads than the {} asked for", settings.min_beads),
                },
                Flag::BelowLod => match result.lod_mfi {
                    Some(limit) => format!(
                        "the MFI is at or below that of the limit of detection, {}{}",
                        num(limit),
                        if settings.show_below_lod {
                            ""
                        } else {
                            ", so the value is not averaged"
                        }
                    ),
                    None => "the MFI is at or below the lowest the curve goes".into(),
                },
                Flag::BelowLowestStandard => format!(
                    "below the lowest standard, {} {units}, where nothing holds the curve in place",
                    num(result.lowest_standard)
                ),
                Flag::AboveTopStandard => format!(
                    "above the top standard, {} {units}, where nothing holds the curve in place",
                    num(result.top_standard)
                ),
                Flag::AboveCurve => "the MFI is at or above the highest the curve goes".into(),
                Flag::HighCv => format!(
                    "the replicates' CV of {}% is above {}%",
                    cv.map(num).unwrap_or_default(),
                    num(settings.max_cv)
                ),
                Flag::PoorRecovery => format!(
                    "the recovery is not between {}% and {}%",
                    num(settings.recovery.0),
                    num(settings.recovery.1)
                ),
                Flag::Excluded => "left out of the analysis by hand".into(),
            };
            math.notes.push(format!("Flagged: {text}."));
        }
    }

    /// The math of a concentration of a well.
    fn well(&self, well: &WellResult, number: WellNumber) -> Math {
        let last = number == WellNumber::Final;
        let value = if last {
            well.final_concentration
        } else {
            well.concentration
        };
        let mut math = Math {
            title: format!(
                "{} {}, {}",
                self.name(),
                if last {
                    "in the undiluted sample"
                } else {
                    "in the assay well"
                },
                self.units()
            ),
            place: format!("Well {} · {}", well.well, well.sample),
            result: value.map(num),
            ..Math::default()
        };
        let curve = self.work.result.curve.as_ref();
        if let Some(curve) = curve {
            let formula = read_formula(curve.model);
            math.formula = if last {
                format!(
                    "{formula} × dilution: the standard curve solved for the concentration that gives the MFI y"
                )
            } else {
                format!("{formula}: the standard curve solved for the concentration that gives the MFI y")
            };
        } else {
            math.notes.push(FEW_STANDARDS.into());
        }
        math.inputs.push(MathInput {
            name: "y, the well's MFI (median of the reporter)".into(),
            value: well.mfi.map(num),
            open: well
                .mfi
                .map(|_| open_well(&well.well, &well.sample, self.name(), "mfi")),
        });
        if let Some(curve) = curve {
            curve_inputs(&mut math, self.name(), curve);
            if let Some(y) = well.mfi {
                match curve.read(y) {
                    Some(read) => read_steps(&mut math, curve, y, &read),
                    None => math.notes.push(off_the_curve(curve, y)),
                }
            }
        }
        if last {
            math.inputs
                .push(input("The sample's dilution", num(well.dilution)));
            if let (Some(concentration), Some(value)) = (well.concentration, well.final_concentration) {
                math.steps.push(step(
                    "Times the dilution",
                    format!("{} × {}", num(concentration), num(well.dilution)),
                    value,
                ));
            }
        }
        self.flags(&mut math, &well.flags, Some(well.count), None);
        math
    }

    /// The points of the fit against the curve; with their mean for R².
    fn points(&self, fit: &FitWork, with_mean: bool) -> MathTable {
        let mut columns = names(&[
            "Well",
            "Level",
            &format!("x, {}", self.units()),
            "y, MFI",
            "log10(y)",
            "log10(curve)",
            "Distance²",
        ]);
        let mut sums = vec![fit.sse];
        if with_mean {
            columns.push("(log10(y) − mean)²".into());
            sums.push(fit.sst);
        }
        MathTable {
            title: "The standards and the curve".into(),
            about: "x is the standard's known concentration and y is its MFI. Every replicate is a point; the blank is not one. Distance² is (log10(y) − log10(curve))². A well opens to its MFI.".into(),
            rows: fit
                .points
                .iter()
                .zip(&self.work.wells)
                .map(|(point, well)| {
                    let level = format!("C{}", well.level);
                    let mut cells = vec![
                        well.well.clone(),
                        level.clone(),
                        num(point.concentration),
                        num(point.mfi),
                        num(point.log_mfi),
                        num(point.log_curve),
                        num((point.log_mfi - point.log_curve).powi(2)),
                    ];
                    if with_mean {
                        cells.push(num((point.log_mfi - fit.mean).powi(2)));
                    }
                    row(cells, Some(open_well(&well.well, &level, self.name(), "mfi")))
                })
                .collect(),
            totals: vec![total("Added up", columns.len(), &sums)],
            columns,
        }
    }

    /// The math of a number of the standard curve.
    fn curve(&self, number: CurveNumber) -> Math {
        let one = |letter: &str, what: &str| format!("{letter} of the {} curve: {what}", self.name());
        let mut math = Math {
            title: match number {
                CurveNumber::Curve => format!("Standard curve of {}", self.name()),
                CurveNumber::R2 => format!("R² of the {} curve", self.name()),
                CurveNumber::FTestP => format!("4PL or 5PL for {}: the p of the F-test", self.name()),
                CurveNumber::A => one("a", "the MFI at no concentration"),
                CurveNumber::B => one("b", "the slope"),
                CurveNumber::C => one("c", "the concentration at the bend"),
                CurveNumber::D => one("d", "the MFI at endless concentration"),
                CurveNumber::G => one("g", "the asymmetry"),
            },
            place: format!("Standards in {}", self.units()),
            ..Math::default()
        };
        let Some(fit) = &self.work.fit else {
            math.notes.push(FEW_STANDARDS.into());
            return math;
        };
        match number {
            CurveNumber::R2 => self.r2(&mut math, fit),
            CurveNumber::FTestP => self.f_test(&mut math, fit),
            _ => self.fitted(&mut math, fit, number),
        }
        if fit.points.iter().any(|p| p.mfi < LOWEST_MFI) {
            math.notes.push(format!(
                "An MFI under {0} counts as {0} in the fit, since 0 has no logarithm.",
                num(LOWEST_MFI)
            ));
        }
        math
    }

    /// The curve, or one of its numbers: found together, by search.
    fn fitted(&self, math: &mut Math, fit: &FitWork, number: CurveNumber) {
        let curve = &fit.curve;
        math.formula = format!(
            "{}, with the numbers that bring it closest to the standards: the smallest sum of (log10(y) − log10(curve))²",
            curve_formula(curve.model)
        );
        math.tables.push(self.points(fit, false));
        math.tables.push(MathTable {
            title: "The numbers of the curve".into(),
            about: "What the sum of squares becomes when one number is 1% lower or higher and the others stay. When both are larger than the sum above, moving that number alone brings the curve no closer.".into(),
            columns: names(&["Number", "Value", "Sum, 1% lower", "Sum, 1% higher"]),
            rows: fit
                .nudged()
                .into_iter()
                .map(|n| {
                    let what = match n.letter {
                        'a' => "a, MFI at no concentration",
                        'b' => "b, slope",
                        'c' => "c, concentration at the bend",
                        'd' => "d, MFI at endless concentration",
                        _ => "g, asymmetry",
                    };
                    let sum = |sum: Option<f64>| sum.map_or_else(|| "no curve".to_owned(), num);
                    row(
                        vec![what.into(), num(n.value), sum(n.lower), sum(n.higher)],
                        None,
                    )
                })
                .collect(),
            totals: Vec::new(),
        });
        let value = match number {
            CurveNumber::A => Some(curve.a),
            CurveNumber::B => Some(curve.b),
            CurveNumber::C => Some(curve.c),
            CurveNumber::D => Some(curve.d),
            CurveNumber::G => Some(curve.g),
            _ => None,
        };
        let search = "from 18 starting curves, all numbers are moved together as long as the sum falls, and the curve with the smallest sum is kept";
        match value {
            Some(_) if number == CurveNumber::G && curve.model == Model::FourPl => {
                math.steps
                    .push(step("A 4PL curve is symmetric", "g held at 1".into(), curve.g));
                math.result = Some(num(curve.g));
            }
            Some(value) => {
                math.steps
                    .push(step("Found by trying, not by a formula", search.into(), value));
                math.result = Some(num(value));
            }
            None => {
                math.steps.push(step(
                    "Found by trying, not by a formula. The smallest sum",
                    search.into(),
                    fit.sse,
                ));
                math.result = Some(equation(curve));
            }
        }
        math.notes.push(format!(
            "This is a {} curve. {}",
            model_name(curve.model),
            self.chosen(fit)
        ));
        math.notes.push("Fitting on log10 MFI weighs every standard the same, whatever its MFI. That is FlowGo's choice: BioLegend's manual does not say how its software weighs them.".into());
    }

    /// Why the curve is a 4PL or a 5PL.
    fn chosen(&self, fit: &FitWork) -> String {
        match self.work.analyte.model.unwrap_or(self.setup.settings.model) {
            ModelChoice::FourPl => "4PL was chosen in the settings.".into(),
            ModelChoice::FivePl if fit.curve.model == Model::FivePl => {
                "5PL was chosen in the settings.".into()
            }
            ModelChoice::Auto if fit.f.is_some() => {
                "An F-test chose between 5PL and 4PL: 5PL is kept when its p is below 0.05.".into()
            }
            _ => "5PL needs standards at five levels above the blank or more, and six points for the F-test, so 4PL was used.".into(),
        }
    }

    fn r2(&self, math: &mut Math, fit: &FitWork) {
        math.formula = "1 − sum of (log10(y) − log10(curve))² ÷ sum of (log10(y) − mean)²".into();
        curve_inputs(math, self.name(), &fit.curve);
        math.tables.push(self.points(fit, true));
        let logs: f64 = fit.points.iter().map(|p| p.log_mfi).sum();
        math.steps.push(step(
            "Mean of log10(y)",
            format!("{} ÷ {}", num(logs), fit.points.len()),
            fit.mean,
        ));
        if fit.curve.r2.is_finite() {
            math.steps.push(step(
                "",
                format!("1 − {} ÷ {}", num(fit.sse), num(fit.sst)),
                fit.curve.r2,
            ));
            math.result = Some(num(fit.curve.r2));
        } else {
            math.notes
                .push("Every standard has the same MFI, so there is no spread to compare with.".into());
        }
        math.notes
            .push(format!("curve is {}.", curve_formula(fit.curve.model)));
    }

    fn f_test(&self, math: &mut Math, fit: &FitWork) {
        math.formula = "The chance of an F this large or larger if the fifth number, g, did nothing. F = (sum of squares of 4PL − sum of squares of 5PL) ÷ (sum of squares of 5PL ÷ (points − 5))".into();
        let (Some(four), Some(five), Some(f), Some(p)) =
            (fit.sse_four, fit.sse_five, fit.f, fit.curve.f_test_p)
        else {
            math.notes.push(self.chosen(fit));
            return;
        };
        let points = fit.points.len();
        let free = points as f64 - 5.0;
        math.inputs
            .push(input("Sum of squares left over by the best 4PL curve", num(four)));
        math.inputs
            .push(input("Sum of squares left over by the best 5PL curve", num(five)));
        math.inputs.push(input("Points", points.to_string()));
        if f.is_finite() {
            math.steps.push(step(
                "What g brings",
                if four < five {
                    format!("the larger of {} − {} and 0", num(four), num(five))
                } else {
                    format!("{} − {}", num(four), num(five))
                },
                (four - five).max(0.0),
            ));
            math.steps.push(step(
                "What is left over for each point to spare",
                format!("{} ÷ ({points} − 5)", num(five)),
                five / free,
            ));
            math.steps.push(step(
                "F",
                format!("{} ÷ {}", num((four - five).max(0.0)), num(five / free)),
                f,
            ));
            math.steps.push(step(
                format!(
                    "The share of the F distribution with 1 and {} degrees of freedom above it",
                    num(free)
                ),
                format!("in Excel, F.DIST.RT({}, 1, {})", num(f), num(free)),
                p,
            ));
        } else {
            math.steps.push(step(
                "",
                "the 5PL curve runs through every point, so F has no end".into(),
                p,
            ));
        }
        math.result = Some(num(p));
        math.notes.push(self.chosen(fit));
    }

    /// The math of a limit, from the blank wells.
    fn limit(&self, work: Option<&LimitWork>, value: Option<f64>, detection: bool) -> Math {
        let what = if detection {
            "Limit of detection"
        } else {
            "Limit of quantification"
        };
        let mut math = Math {
            title: format!("{what} of {}, {}", self.name(), self.units()),
            place: "In the assay well, before any dilution".into(),
            result: value.map(num),
            ..Math::default()
        };
        let curve = self.work.result.curve.as_ref();
        let Some(work) = work else {
            math.notes
                .push("There are no blank (C0) wells with beads, so there is no limit.".into());
            return math;
        };
        let sds = num(work.sds);
        math.formula = format!("The concentration whose MFI is the blank's mean + {sds} × its SD");
        if let Some(curve) = curve {
            math.formula += &format!(". On the curve: {}", read_formula(curve.model));
        }
        math.inputs
            .push(input("How many SD above the blank", sds.clone()));
        let blanks = self.work.levels.get(&0).map_or(&[][..], Vec::as_slice);
        let far: Vec<f64> = blanks.iter().map(|(_, b)| (b.mfi - work.mean).powi(2)).collect();
        math.tables.push(MathTable {
            title: "The blank wells (C0)".into(),
            about: "A well opens to its MFI.".into(),
            columns: names(&["Well", "MFI", "(MFI − mean)²"]),
            rows: blanks
                .iter()
                .zip(&far)
                .map(|((well, bead), far)| {
                    row(
                        vec![well.clone(), num(bead.mfi), num(*far)],
                        Some(open_well(well, "C0", self.name(), "mfi")),
                    )
                })
                .collect(),
            totals: vec![total(
                "Added up",
                3,
                &[blanks.iter().map(|(_, b)| b.mfi).sum(), far.iter().sum()],
            )],
        });
        let sum: f64 = blanks.iter().map(|(_, b)| b.mfi).sum();
        math.steps.push(step(
            "Mean MFI of the blank",
            format!("{} ÷ {}", num(sum), blanks.len()),
            work.mean,
        ));
        match work.sd {
            Some(sd) => math.steps.push(step(
                "Its SD",
                format!("sqrt({} ÷ ({} − 1))", num(far.iter().sum()), blanks.len()),
                sd,
            )),
            None => math.notes.push("One blank well has no SD, so 0 is used.".into()),
        }
        let above = work.mean + work.margin;
        math.steps.push(step(
            "Mean + SDs",
            format!(
                "{} {} × {}",
                num(work.mean),
                plus(work.sds),
                num(work.sd.unwrap_or(0.0))
            ),
            above,
        ));
        if let Some((lowest, added)) = work.floor {
            math.steps.push(step(
                if added > work.margin {
                    "That is not above the lowest the curve goes, so the limit is a hair above the curve's lowest"
                } else {
                    "That is not above the lowest the curve goes, so the SDs are added to the curve's lowest"
                },
                format!("{} {}", num(lowest), plus(added)),
                work.mfi,
            ));
        }
        if let Some(curve) = curve {
            curve_inputs(&mut math, self.name(), curve);
            match &work.read {
                Some(read) => {
                    math.notes
                        .push(format!("y is the limit as MFI, {}.", num(work.mfi)));
                    read_steps(&mut math, curve, work.mfi, read);
                }
                None => math.notes.push(off_the_curve(curve, work.mfi)),
            }
        } else {
            math.notes.push(FEW_STANDARDS.into());
        }
        math.notes.push(
            if detection {
                "The rule is FlowGo's choice: BioLegend's manual does not give the one its software uses."
            } else {
                "The rule is FlowGo's choice, the usual 10 SD unless you change it: BioLegend's manual shows a limit of quantification without its rule."
            }
            .into(),
        );
        math
    }

    /// The math of a standard's recovery.
    fn standard(&self, level: u8) -> Option<Math> {
        let point = self.work.result.standards.iter().find(|p| p.level == level)?;
        let wells = self.work.levels.get(&level)?;
        let setup = self.setup;
        let mut math = Math {
            title: format!("Recovery of standard C{level} of {}, %", self.name()),
            place: format!("{} wells", wells.len()),
            formula: "100 × the concentration read back from the curve ÷ the known one".into(),
            result: point.recovery.and_then(known),
            ..Math::default()
        };
        if wells.len() == 1 {
            math.place = "1 well".into();
        }
        math.tables.push(MathTable {
            title: format!("The wells of C{level}"),
            about: "A well opens to its MFI.".into(),
            columns: names(&["Well", "Beads", "MFI"]),
            rows: wells
                .iter()
                .map(|(well, bead)| {
                    row(
                        vec![well.clone(), bead.count.to_string(), num(bead.mfi)],
                        Some(open_well(well, &format!("C{level}"), self.name(), "mfi")),
                    )
                })
                .collect(),
            totals: vec![total("Added up", 3, &[wells.iter().map(|(_, b)| b.mfi).sum()])],
        });
        if level == 0 {
            math.notes
                .push("The blank has no concentration to recover. It sets the limits.".into());
        } else {
            math.inputs.push(input(
                format!("Top standard, {}", self.units()),
                num(self.work.analyte.top_concentration),
            ));
            math.inputs
                .push(input("Dilution per level", num(setup.standard_dilution)));
            math.steps.push(step(
                format!(
                    "Known concentration, {} levels below the top",
                    i32::from(setup.top_level) - i32::from(level)
                ),
                format!(
                    "{} ÷ {} ^ ({} − {level})",
                    num(self.work.analyte.top_concentration),
                    arg(setup.standard_dilution),
                    setup.top_level
                ),
                point.expected,
            ));
        }
        let sum: f64 = wells.iter().map(|(_, b)| b.mfi).sum();
        math.steps.push(step(
            "Mean MFI, called y",
            format!("{} ÷ {}", num(sum), wells.len()),
            point.mfi_mean,
        ));
        if let Some(curve) = &self.work.result.curve {
            curve_inputs(&mut math, self.name(), curve);
            match curve.read(point.mfi_mean) {
                Some(read) => {
                    math.formula += &format!(". On the curve: {}", read_formula(curve.model));
                    read_steps(&mut math, curve, point.mfi_mean, &read);
                }
                None => math.notes.push(off_the_curve(curve, point.mfi_mean)),
            }
        } else {
            math.notes.push(FEW_STANDARDS.into());
        }
        if let (Some(back), Some(recovery)) = (point.back_calculated, point.recovery) {
            math.steps.push(step(
                "Recovery, %",
                format!("{} ÷ {} × 100", num(back), num(point.expected)),
                recovery,
            ));
        }
        self.flags(&mut math, &point.flags, None, None);
        Some(math)
    }

    /// The math of a number of a sample.
    fn sample(&self, work: &SampleWork<'_>, asked: Option<SampleNumber>) -> Math {
        let result = work.result;
        let number = asked.unwrap_or(
            if result.mean.is_none() && result.lod.is_some() && result.flags.contains(&Flag::BelowLod) {
                SampleNumber::Lod
            } else {
                SampleNumber::Mean
            },
        );
        let mut math = Math {
            title: match number {
                SampleNumber::Mean => format!("{}, {}", self.name(), self.units()),
                SampleNumber::Cv => format!("CV of the replicates of {}, %", self.name()),
                SampleNumber::Lod => {
                    format!(
                        "Limit of detection of {} in the sample, {}",
                        self.name(),
                        self.units()
                    )
                }
            },
            place: format!("{} · {}", result.sample, result.wells.join(", ")),
            ..Math::default()
        };
        if number == SampleNumber::Lod {
            self.sample_limit(&mut math, work, asked.is_none());
            return math;
        }
        let values: Vec<f64> = work.wells.iter().filter_map(|w| w.1).collect();
        let mean = result.mean;
        let far = |value: f64| (value - mean.unwrap_or(0.0)).powi(2);
        let with_cv = number == SampleNumber::Cv;
        let mut columns = names(&["Well", "Averaged", "Concentration"]);
        if with_cv {
            columns.push("(concentration − mean)²".into());
        }
        let left_out = work.wells.iter().any(|w| w.1.is_none());
        let sums: Vec<f64> = if with_cv {
            vec![values.iter().sum(), values.iter().map(|v| far(*v)).sum()]
        } else {
            vec![values.iter().sum()]
        };
        math.tables.push(MathTable {
            title: "The sample's wells".into(),
            about: "Each well's concentration, times its dilution. A well opens to its math.".into(),
            rows: work
                .wells
                .iter()
                .map(|(well, value)| {
                    let averaged = match value {
                        Some(_) => "yes",
                        None if well.flags.contains(&Flag::Excluded) => "no, left out by hand",
                        None if well.flags.contains(&Flag::NoData) => "no beads",
                        None if well.flags.contains(&Flag::NoCurve) => "no curve",
                        None if well.flags.contains(&Flag::AboveCurve) => "no, above the curve",
                        None => "no, below the limit of detection",
                    };
                    let shown = well.final_concentration.map(num).unwrap_or_default();
                    let mut cells = vec![well.well.clone(), averaged.into(), shown];
                    if with_cv {
                        cells.push(value.map(|v| num(far(v))).unwrap_or_default());
                    }
                    let open = open_well(&well.well, &well.sample, self.name(), "final");
                    row(cells, Some(open))
                })
                .collect(),
            // A sum under values that are not all in it would mislead.
            totals: if left_out || values.is_empty() {
                Vec::new()
            } else {
                vec![total("Added up", columns.len(), &sums)]
            },
            columns,
        });
        let sum = |values: &[f64]| {
            if left_out && values.len() <= 12 {
                let terms: Vec<String> = values.iter().map(|v| num(*v)).collect();
                format!("({})", terms.join(" + "))
            } else {
                num(values.iter().sum())
            }
        };
        match (mean, number) {
            (None, _) => {
                math.formula = "Sum of the wells' concentrations ÷ wells".into();
                math.notes
                    .push("No well has a concentration that can be averaged.".into());
            }
            (Some(mean), SampleNumber::Cv) => {
                math.formula = "100 × SD ÷ mean of the wells' concentrations".into();
                math.inputs.push(opens(
                    "Mean",
                    mean,
                    Some(open_sample(self.name(), &result.sample, "mean")),
                ));
                match (work.sd, result.cv.filter(|cv| cv.is_finite())) {
                    (Some(sd), Some(cv)) => {
                        let squares: Vec<f64> = values.iter().map(|v| far(*v)).collect();
                        math.steps.push(step(
                            "SD",
                            format!("sqrt({} ÷ ({} − 1))", sum(&squares), values.len()),
                            sd,
                        ));
                        math.steps
                            .push(step("CV, %", format!("{} ÷ {} × 100", num(sd), num(mean)), cv));
                        math.result = Some(num(cv));
                    }
                    _ => math
                        .notes
                        .push("A CV needs two wells or more, and a mean that is not 0.".into()),
                }
            }
            (Some(mean), _) => {
                math.formula = "Sum of the wells' concentrations ÷ wells".into();
                math.steps.push(step(
                    "Mean of the wells averaged",
                    format!("{} ÷ {}", sum(&values), values.len()),
                    mean,
                ));
                math.result = Some(num(mean));
                if let Some(cv) = result.cv.filter(|cv| cv.is_finite()) {
                    math.tables.push(MathTable {
                        title: "How far the wells lie apart".into(),
                        about: "It opens to its math.".into(),
                        columns: names(&["", "%"]),
                        rows: vec![row(
                            vec!["CV".into(), num(cv)],
                            Some(open_sample(self.name(), &result.sample, "cv")),
                        )],
                        totals: Vec::new(),
                    });
                }
            }
        }
        self.flags(&mut math, &result.flags, None, result.cv);
        math
    }

    /// The limit of detection of a sample; `shown` when it stands in for the
    /// sample's value.
    fn sample_limit(&self, math: &mut Math, work: &SampleWork<'_>, shown: bool) {
        math.formula = "Limit of detection in the assay well × the sample's dilution".into();
        let dilution = work.wells.first().map_or(1.0, |(well, _)| well.dilution);
        match (self.work.result.lod, work.result.lod) {
            (Some(lod), Some(value)) => {
                math.inputs.push(opens(
                    "Limit of detection in the assay well",
                    lod,
                    Some(open_limit(self.name(), "lod")),
                ));
                math.inputs.push(input("The sample's dilution", num(dilution)));
                math.steps
                    .push(step("", format!("{} × {}", num(lod), num(dilution)), value));
                math.result = Some(num(value));
            }
            _ => math.notes.push("This analyte has no limit of detection.".into()),
        }
        if work.wells.iter().any(|(well, _)| well.dilution != dilution) {
            math.notes
                .push("The sample's wells have different dilutions. The first well's is used.".into());
        }
        if shown {
            math.notes.push("No well of the sample has a value to average, so the screen shows that it is below the limit.".into());
            math.tables.push(MathTable {
                title: "The sample's wells".into(),
                about: "A well opens to its math.".into(),
                columns: names(&["Well", "MFI", "Concentration"]),
                rows: work
                    .wells
                    .iter()
                    .map(|(well, _)| {
                        row(
                            vec![
                                well.well.clone(),
                                well.mfi.map(num).unwrap_or_default(),
                                well.final_concentration.map(num).unwrap_or_default(),
                            ],
                            Some(open_well(&well.well, &well.sample, self.name(), "final")),
                        )
                    })
                    .collect(),
                totals: Vec::new(),
            });
            self.flags(math, &work.result.flags, None, work.result.cv);
        }
    }
}

/// The math of the median over the beads that FlowGo found in a well.
/// `middle` is nothing when they are no longer those of the run.
fn median_math(
    well: &WellResult,
    (set, id): (BeadSet, u32),
    channels: &Channels,
    gates: Option<(&BeadGates, bool)>,
    middle: Option<Middle>,
) -> Math {
    let bead = format!("{set:?}{id}");
    let mut math = Math {
        title: format!("MFI of {}: median of {}", well.analyte, channels.reporter.trim()),
        place: format!("Beads {bead} · well {} · {}", well.well, well.sample),
        formula: "The middle value once the beads are sorted; with an even number of beads, halfway between the two in the middle".into(),
        inputs: vec![input("Beads", well.count.to_string())],
        result: well.mfi.map(num),
        ..Math::default()
    };
    match (middle, well.mfi) {
        (Some(m), Some(value)) if m.values % 2 == 1 => math.steps.push(step(
            format!("Value {} of {}, sorted", m.values / 2 + 1, m.values),
            "the middle value".into(),
            value,
        )),
        (Some(m), Some(value)) => math.steps.push(step(
            format!(
                "Values {} and {} of {}, sorted",
                m.values / 2,
                m.values / 2 + 1,
                m.values
            ),
            format!("({} + {}) ÷ 2", num(m.low), num(m.high)),
            value,
        )),
        (None, Some(_)) => math.notes.push(
            "The beads found now are not those of the run, so the values in the middle cannot be shown."
                .into(),
        ),
        (_, None) => math
            .notes
            .push("No beads of this analyte were found in the well.".into()),
    }
    let classification = channels.classification.trim();
    let Some((gates, edited)) = gates else {
        return math;
    };
    let mut rows = Vec::new();
    if let Some((_, center, sd)) = gates.scatter.iter().find(|g| g.0 == set) {
        for (axis, name) in [&channels.fsc, &channels.ssc].into_iter().enumerate() {
            let reach = SD_LIMIT * sd[axis];
            rows.push(row(
                vec![
                    format!("log10({})", name.trim()),
                    num(center[axis] - reach),
                    num(center[axis] + reach),
                ],
                None,
            ));
        }
    }
    if let Some((_, _, low, high)) = gates
        .ids
        .iter()
        .find(|g| g.0 == set && g.1 == id && g.2.is_finite())
    {
        rows.push(row(
            vec![format!("log10({classification})"), num(*low), num(*high)],
            None,
        ));
    }
    if !rows.is_empty() {
        math.tables.push(MathTable {
            title: format!("Which events count as {bead}"),
            about: format!(
                "Beads {set:?} lie in an oval on scatter that reaches this far on each axis, {} robust SD from its center. Among them, {bead} has this range of {classification}. {}",
                num(SD_LIMIT),
                if edited {
                    "These gates were edited by hand."
                } else {
                    "FlowGo found these gates in the well's own events."
                }
            ),
            columns: names(&["Axis", "From", "To"]),
            rows,
            totals: Vec::new(),
        });
    }
    math
}

impl Session {
    /// The math behind one number of the last LEGENDplex run.
    pub fn legendplex_math(&self, arguments: &LegendplexMathArgs) -> Result<Math, AppError> {
        let run = self.last_legendplex()?;
        let mut math = self.legendplex_number(&run, arguments)?;
        let revision = self.lock().as_ref().map(|open| open.file.revision());
        if revision != Some(run.revision) {
            math.notes.insert(0, CHANGED_SINCE.into());
        }
        Ok(math)
    }

    fn legendplex_number(&self, run: &LastRun, arguments: &LegendplexMathArgs) -> Result<Math, AppError> {
        if let LegendplexMathArgs::Well {
            analyte,
            well,
            sample,
            number: WellNumber::Mfi,
        } = arguments
        {
            return self.legendplex_median(run, find_well(&run.reply.results, analyte, well, sample)?);
        }
        number_math(&run.config.setup, &run.reply, arguments)
    }

    /// The math of a well's median: of the beads FlowGo found, or of the
    /// analyte's gate.
    fn legendplex_median(&self, run: &LastRun, well: &WellResult) -> Result<Math, AppError> {
        let config = &run.config;
        let used = run
            .reply
            .samples
            .iter()
            .find(|u| u.used == "used" && u.well.as_deref() == Some(&well.well))
            .ok_or_else(|| AppError::not_found(format!("No sample was measured in well {}.", well.well)))?;
        let sample = self.sampled(used.sample)?;
        let reporter = config.channels.reporter.trim();
        if config.source == BeadSource::Gates {
            let gate = config.gates.get(&well.analyte).map_or("", |g| g.trim());
            return self.statistic_math(&StatMathArgs {
                sample: used.sample,
                request: StatSpec {
                    population: Some(find_population(&sample, gate)?.0),
                    stat: "median".into(),
                    parameter: sample.position(reporter),
                    percentile: None,
                    of: None,
                },
                front: None,
            });
        }
        let analyte = config
            .setup
            .analytes
            .iter()
            .find(|a| a.name == well.analyte)
            .ok_or_else(|| AppError::not_found(format!("The run has no analyte {}.", well.analyte)))?;
        let bead = (analyte.set, analyte.bead_id);
        let found = self.legendplex_beads(&sample, config, &well.well)?;
        let middle = found
            .beads
            .iter()
            .find(|b| (b.0, b.1) == bead)
            .filter(|b| b.2.len() == well.count)
            .and_then(|b| middle(&b.2))
            .filter(|m| Some(m.median) == well.mfi);
        let gates = run
            .reply
            .gates
            .get(&well.well)
            .map(|(gates, _)| (gates, config.edited_gates.contains_key(&well.well)));
        Ok(median_math(well, bead, &config.channels, gates, middle))
    }
}

fn find_well<'a>(
    results: &'a flowgo_legendplex::Results,
    analyte: &str,
    well: &str,
    sample: &str,
) -> Result<&'a WellResult, AppError> {
    results
        .wells
        .iter()
        .find(|w| w.well == well && w.analyte == analyte && w.sample == sample)
        .ok_or_else(|| AppError::not_found(format!("The run has no {analyte} of {sample} in well {well}.")))
}

/// The math of a number that follows from the medians.
fn number_math(
    setup: &Setup,
    reply: &crate::legendplex::RunReply,
    arguments: &LegendplexMathArgs,
) -> Result<Math, AppError> {
    let results = &reply.results;
    let (LegendplexMathArgs::Sample { analyte, .. }
    | LegendplexMathArgs::Well { analyte, .. }
    | LegendplexMathArgs::Curve { analyte, .. }
    | LegendplexMathArgs::Lod { analyte }
    | LegendplexMathArgs::Loq { analyte }
    | LegendplexMathArgs::Standard { analyte, .. }) = arguments;
    let work = analyte_work(setup, &reply.measurements, results, analyte)
        .ok_or_else(|| AppError::not_found(format!("The run has no analyte {analyte}.")))?;
    let writer = Writer { setup, work: &work };
    match arguments {
        LegendplexMathArgs::Sample { sample, number, .. } => {
            sample_work(&setup.settings, results, sample, analyte)
                .map(|of| writer.sample(&of, *number))
                .ok_or_else(|| AppError::not_found(format!("The run has no sample {sample}.")))
        }
        LegendplexMathArgs::Well {
            well, sample, number, ..
        } => Ok(writer.well(find_well(results, analyte, well, sample)?, *number)),
        LegendplexMathArgs::Curve { number, .. } => Ok(writer.curve(*number)),
        LegendplexMathArgs::Lod { .. } => Ok(writer.limit(work.lod.as_ref(), work.result.lod, true)),
        LegendplexMathArgs::Loq { .. } => Ok(writer.limit(work.loq.as_ref(), work.result.loq, false)),
        LegendplexMathArgs::Standard { level, .. } => writer
            .standard(*level)
            .ok_or_else(|| AppError::not_found(format!("The run has no standard C{level} of {analyte}."))),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use flowgo_legendplex::{Analyte, BeadStat, Exclusion, Measurements, SampleWell, StandardWell, analyze};

    use super::*;
    use crate::legendplex::RunReply;
    use crate::math::testing;

    /// A made-up plate of one analyte: standards in duplicate, a little off
    /// an asymmetric curve, and samples of every kind.
    fn plate(model: ModelChoice) -> (Setup, Measurements) {
        let mfi = |x: f64| 40_000.0 - 39_960.0 / (1.0 + (x / 900.0).powf(1.2)).powf(0.6);
        let mut setup = Setup {
            analytes: vec![Analyte {
                name: "IL-6".into(),
                bead_id: 4,
                top_concentration: 10_000.0,
                model: Some(model),
                ..Analyte::default()
            }],
            ..Setup::default()
        };
        let mut data = Measurements::new();
        let mut put = |well: &str, mfi: f64, count: usize| {
            data.insert(
                well.into(),
                BTreeMap::from([("IL-6".to_owned(), BeadStat { mfi, count })]),
            );
        };
        for level in 0..=7u8 {
            let x = if level == 0 {
                0.0
            } else {
                10_000.0 / 4f64.powi(7 - i32::from(level))
            };
            for (row, off) in [("A", 1.03), ("B", 0.98)] {
                let well = format!("{row}{}", level + 1);
                let wobble = 1.0 + 0.01 * f64::from(level % 3);
                put(&well, mfi(x) * off * wobble, 300);
                setup.standards.push(StandardWell { well, level });
            }
        }
        for (well, sample, value, count, dilution) in [
            ("C1", "Pair", mfi(500.0), 300, 2.0),
            ("C2", "Pair", mfi(620.0), 300, 2.0),
            ("C3", "Spread", mfi(50.0), 40, 1.0),
            ("C4", "Spread", mfi(400.0), 300, 1.0),
            ("C5", "Low", 41.0, 300, 4.0),
            ("C6", "Low", 20.0, 300, 4.0),
            ("C7", "High", 90_000.0, 300, 1.0),
            ("C8", "Out", mfi(300.0), 300, 1.0),
            ("C9", "Out", mfi(310.0), 300, 1.0),
            ("C10", "Beyond", mfi(20_000.0), 300, 1.0),
            ("C11", "Mixed", 41.0, 300, 1.0),
            ("C12", "Mixed", mfi(100.0), 300, 1.0),
        ] {
            put(well, value, count);
            setup.samples.push(SampleWell {
                well: well.into(),
                sample: sample.into(),
                dilution,
            });
        }
        setup.samples.push(SampleWell {
            well: "D1".into(),
            sample: "Empty".into(),
            dilution: 1.0,
        });
        for well in ["C9", "B4"] {
            setup.excluded.push(Exclusion {
                well: well.into(),
                analyte: None,
            });
        }
        (setup, data)
    }

    fn reply(setup: &Setup, data: &Measurements) -> RunReply {
        RunReply {
            results: analyze(setup, data),
            measurements: data.clone(),
            gates: BTreeMap::new(),
            samples: Vec::new(),
            problems: Vec::new(),
        }
    }

    fn math(setup: &Setup, reply: &RunReply, open: &Open) -> Math {
        let arguments = serde_json::from_value(open.args.clone()).unwrap();
        number_math(setup, reply, &arguments).unwrap()
    }

    /// Checks one number, and what it opens to but for the medians.
    fn check(setup: &Setup, reply: &RunReply, open: &Open, value: Option<f64>) -> usize {
        let opened = |open: &Open| (open.args["number"] != "mfi").then(|| math(setup, reply, open));
        testing::check(&math(setup, reply, open), value, None, &opened)
    }

    /// Checks every number of a run. Gives how many steps were redone.
    fn check_all(setup: &Setup, reply: &RunReply) -> usize {
        let results = &reply.results;
        let mut count = 0;
        for analyte in &results.analytes {
            let name = &analyte.name;
            count += check(setup, reply, &open_limit(name, "lod"), analyte.lod);
            count += check(setup, reply, &open_limit(name, "loq"), analyte.loq);
            for point in &analyte.standards {
                let open = command(json!({ "of": "standard", "analyte": name, "level": point.level }));
                count += check(setup, reply, &open, point.recovery);
            }
            if let Some(curve) = &analyte.curve {
                for (number, value) in [
                    ("a", Some(curve.a)),
                    ("b", Some(curve.b)),
                    ("c", Some(curve.c)),
                    ("d", Some(curve.d)),
                    ("g", Some(curve.g)),
                    ("r2", Some(curve.r2)),
                    ("f_test_p", curve.f_test_p),
                ] {
                    count += check(setup, reply, &open_curve(name, number), value);
                }
            }
        }
        for well in &results.wells {
            for (number, value) in [
                ("concentration", well.concentration),
                ("final", well.final_concentration),
            ] {
                let open = open_well(&well.well, &well.sample, &well.analyte, number);
                count += check(setup, reply, &open, value);
            }
        }
        for sample in &results.samples {
            for (number, value) in [("mean", sample.mean), ("cv", sample.cv), ("lod", sample.lod)] {
                let open = open_sample(&sample.analyte, &sample.sample, number);
                count += check(setup, reply, &open, value);
            }
        }
        count
    }

    #[test]
    fn every_number_of_a_run_is_redone_from_its_steps() {
        for (choice, model) in [
            (ModelChoice::Auto, None),
            (ModelChoice::FourPl, Some(Model::FourPl)),
            (ModelChoice::FivePl, Some(Model::FivePl)),
        ] {
            let (setup, data) = plate(choice);
            let reply = reply(&setup, &data);
            let curve = reply.results.analytes[0].curve.as_ref().unwrap();
            assert!(model.is_none_or(|model| model == curve.model));
            assert!(check_all(&setup, &reply) > 100);
            // Moving any one number of the curve brings it no closer.
            let work = analyte_work(&setup, &reply.measurements, &reply.results, "IL-6").unwrap();
            assert_eq!(work.fit.as_ref().map(|f| &f.curve), Some(curve));
            let fit = work.fit.as_ref().unwrap();
            for nudged in fit.nudged() {
                let least = nudged.lower.unwrap().min(nudged.higher.unwrap());
                assert!(least >= fit.sse * (1.0 - 1e-9), "{nudged:?} {}", fit.sse);
            }
        }
    }

    /// The number the screen shows for a sample.
    fn shown(setup: &Setup, reply: &RunReply, sample: &str) -> Math {
        let open = command(json!({ "of": "sample", "analyte": "IL-6", "sample": sample }));
        math(setup, reply, &open)
    }

    #[test]
    fn what_was_left_out_is_said() {
        let (setup, data) = plate(ModelChoice::Auto);
        let reply = reply(&setup, &data);
        let low = shown(&setup, &reply, "Low");
        let lod = reply.results.analytes[0].lod.unwrap();
        assert_eq!(low.result, Some(num(lod * 4.0)));
        assert!(low.title.starts_with("Limit of detection"));
        for (sample, said) in [
            ("Spread", "CV of"),
            ("Spread", "fewer beads"),
            ("High", "No well has a concentration"),
            ("High", "above the highest the curve goes"),
            ("Out", "no, left out by hand"),
            ("Beyond", "above the top standard"),
            ("Mixed", "no, below the limit of detection"),
            ("Empty", "no beads"),
        ] {
            let text = format!("{:?}", shown(&setup, &reply, sample));
            assert!(text.contains(said), "{sample}: {said}: {text}");
        }
    }

    #[test]
    fn a_plate_without_a_curve_says_why() {
        let (mut setup, data) = plate(ModelChoice::Auto);
        setup.standards.retain(|w| w.level < 4);
        let few = reply(&setup, &data);
        assert!(few.results.analytes[0].curve.is_none());
        check_all(&setup, &few);
        for open in [open_curve("IL-6", "r2"), open_limit("IL-6", "lod")] {
            let math = math(&setup, &few, &open);
            assert!(math.result.is_none());
            assert!(math.notes.iter().any(|n| n == FEW_STANDARDS));
        }

        // No blank, then one that lies under the curve.
        let (mut setup, mut data) = plate(ModelChoice::Auto);
        setup.standards.retain(|w| w.level > 0 || w.well == "A1");
        data.get_mut("A1").unwrap().get_mut("IL-6").unwrap().mfi = 5.0;
        let one = reply(&setup, &data);
        check_all(&setup, &one);
        let text = format!("{:?}", math(&setup, &one, &open_limit("IL-6", "lod")));
        assert!(text.contains("One blank well has no SD") && text.contains("a hair above"));
        setup.standards.retain(|w| w.level > 0);
        let none = reply(&setup, &data);
        check_all(&setup, &none);
        let math = math(&setup, &none, &open_limit("IL-6", "loq"));
        assert!(math.notes.iter().any(|n| n.contains("no blank")));
    }
}
