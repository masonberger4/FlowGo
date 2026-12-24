//! What the math of the platforms that fit a model to a histogram has in
//! common (math_cellcycle.rs, math_proliferation.rs): the numbers a fit
//! found, its bins, and the events on the scale.

use flowgo_platforms::Searched;
use serde_json::{Value, json};

use crate::binned::Binned;
use crate::math::{Math, MathInput, MathTable, Open, input, names, num, row, step, total};

/// How every fit looks for its numbers.
pub(crate) const SEARCH: &str =
    "from the start in the table, all numbers are moved together as long as the sum falls";

/// What the first column of a table of bins is.
const BIN: &str = "Bin";

/// One number of a fit, for [`numbers`].
pub(crate) struct Number {
    /// What it is.
    pub name: String,
    /// Where the search started, or how it was fixed.
    pub start: String,
    /// The value.
    pub value: f64,
    /// The sum with it 1% lower and 1% higher, or nothing for one that is
    /// not searched for.
    pub moved: Option<(Option<f64>, Option<f64>)>,
}

impl Number {
    /// A number that was searched for, or one that the settings give.
    pub fn new(name: &str, value: f64, searched: Option<Searched>, held: &str) -> Self {
        Self {
            name: name.to_owned(),
            start: searched.map_or_else(|| held.to_owned(), |s| num(s.start)),
            value,
            moved: searched.map(|s| (s.lower, s.higher)),
        }
    }
}

/// The numbers a fit found, with what moving each would do.
pub(crate) fn numbers(rows: Vec<Number>) -> MathTable {
    MathTable {
        title: "The numbers of the model".into(),
        about: "Start is where the search began. The last two columns are what the sum in the table of bins becomes when one number is 1% lower or higher and the others stay. When both are larger than that sum, moving the number alone brings the model no closer.".into(),
        columns: names(&["Number", "Start", "Found", "Sum, 1% lower", "Sum, 1% higher"]),
        rows: rows
            .into_iter()
            .map(|n| {
                let sum = |sum: Option<f64>| sum.map_or_else(|| "no model".to_owned(), num);
                let (lower, higher) = n
                    .moved
                    .map_or_else(|| ("–".to_owned(), "–".to_owned()), |(l, h)| (sum(l), sum(h)));
                row(vec![n.name, n.start, num(n.value), lower, higher], None)
            })
            .collect(),
        totals: Vec::new(),
    }
}

/// A table of bins, each with what `cells` gives for it. The last column is
/// added up to `sum`.
pub(crate) fn bins(
    title: &str,
    about: String,
    columns: &[&str],
    shown: impl Iterator<Item = usize>,
    cells: impl Fn(usize) -> Vec<f64>,
    sum: f64,
) -> MathTable {
    let mut all = names(&[BIN]);
    all.extend(names(columns));
    MathTable {
        title: title.into(),
        about,
        rows: shown
            .map(|bin| {
                let mut line = vec![(bin + 1).to_string()];
                line.extend(cells(bin).into_iter().map(num));
                row(line, None)
            })
            .collect(),
        totals: vec![total("Added up", all.len(), &[sum])],
        columns: all,
    }
}

/// The root of the mean of the squares that a table of bins adds up.
pub(crate) fn root_mean_square(math: &mut Math, squares: f64, bins: usize, result: f64) {
    math.steps.push(step(
        "The mean over the bins",
        format!("{} ÷ {bins}", num(squares)),
        squares / bins as f64,
    ));
    math.steps.push(step(
        "Its square root",
        format!("sqrt({})", num(squares / bins as f64)),
        result,
    ));
    math.result = Some(num(result));
}

/// The count of a population, which opens to its own math.
pub(crate) fn events_input(sample: u64, population: Option<u64>, events: u64) -> MathInput {
    MathInput {
        open: Some(Open {
            command: "math.stat",
            args: json!({ "sample": sample, "population": population, "stat": "count" }),
        }),
        ..input("Events of the population", events.to_string())
    }
}

/// The events on the histogram's scale.
pub(crate) fn on_scale(math: &mut Math, events: MathInput, binned: &Binned, (min, max): (f64, f64)) {
    math.formula = "Events with a value from the low end of the scale up to its high end".into();
    math.inputs = vec![
        events,
        input("Low end of the scale", num(min)),
        input("High end of the scale", num(max)),
        input("Events under the low end", binned.below.to_string()),
        input("Events at the high end or over it", binned.above.to_string()),
    ];
    let mut text = format!("{} − {} − {}", binned.events, binned.below, binned.above);
    if binned.no_number > 0 {
        math.inputs.push(input(
            "Events whose value is not a number",
            binned.no_number.to_string(),
        ));
        text.push_str(&format!(" − {}", binned.no_number));
    }
    math.steps.push(step("", text, binned.on_scale as f64));
    math.result = Some(num(binned.on_scale as f64));
}

/// The command for another number of the same analysis.
pub(crate) fn same(command: &'static str, analysis: &impl serde::Serialize, number: Value) -> Open {
    let mut args = json!(analysis);
    if let (Some(args), Value::Object(number)) = (args.as_object_mut(), number) {
        args.extend(number);
    }
    Open { command, args }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use std::cell::Cell;
    use std::fs;
    use std::path::PathBuf;

    use flowgo_fcs::write::{FcsWriter, WriteParameter};
    use serde_json::{Value, json};

    use crate::math::{Math, Open, testing};
    use crate::{Reply, Session, SessionConfig, dispatch};

    fn call(session: &Session, command: &str, arguments: Value) -> Value {
        match dispatch(session, command, arguments) {
            Ok(Reply::Json(value)) => value,
            other => panic!("{command} gave {other:?}"),
        }
    }

    /// The math of a number, with everything it opens to checked once more.
    struct Checker<'a> {
        session: &'a Session,
        redone: Cell<usize>,
    }

    impl Checker<'_> {
        fn math(&self, command: &str, args: &Value) -> Math {
            let args = args.clone();
            let read = |e| panic!("{command}: {e}");
            match command {
                "math.cellcycle" => self
                    .session
                    .cell_cycle_math(&serde_json::from_value(args).unwrap_or_else(read)),
                "math.proliferation" => self
                    .session
                    .proliferation_math(&serde_json::from_value(args).unwrap()),
                "math.kinetics" => self.session.kinetics_math(&serde_json::from_value(args).unwrap()),
                "math.stat" => self
                    .session
                    .statistic_math(&serde_json::from_value(args).unwrap()),
                other => panic!("{other}"),
            }
            .unwrap_or_else(|e| panic!("{command}: {e:?}"))
        }

        fn check(&self, command: &str, analysis: &Value, number: Value, value: &Value) -> Math {
            let mut args = analysis.clone();
            for (key, value) in number.as_object().unwrap() {
                args[key] = value.clone();
            }
            // The command is reached by its name too.
            call(self.session, command, args.clone());
            let math = self.math(command, &args);
            let open = |open: &Open| Some(self.math(open.command, &open.args));
            let redone = testing::check(&math, value.as_f64(), None, &open);
            self.redone.set(self.redone.get() + redone);
            math
        }
    }

    /// Deterministic normal values (xorshift64* and Box-Muller).
    struct Rng(u64);

    impl Rng {
        fn uniform(&mut self) -> f64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
        }

        fn normal(&mut self) -> f64 {
            let u = self.uniform().max(1e-300);
            (-2.0 * u.ln()).sqrt() * (2.0 * std::f64::consts::PI * self.uniform()).cos()
        }
    }

    /// A sample of 6,000 events with Time (0 to 100 s), DNA (55% G1 at
    /// 50,000, 30% S, 15% G2), a dye that divided up to three times, and a
    /// calcium dye that goes up half way.
    fn workspace(name: &str) -> (Session, PathBuf, u64) {
        let dir = std::env::temp_dir().join(format!("flowgo-math-fit-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("made-up.fcs");
        let parameters = [
            WriteParameter::new("Time".to_owned(), 1_024.0),
            WriteParameter::new("DAPI-A".to_owned(), 262_144.0),
            WriteParameter::new("CFSE-A".to_owned(), 262_144.0),
            WriteParameter::new("Ca-A".to_owned(), 262_144.0),
        ];
        let timestep = [("$TIMESTEP".to_owned(), "0.1".to_owned())];
        let events = 6_000_u64;
        let mut writer =
            FcsWriter::new(fs::File::create(&path).unwrap(), &parameters, events, &timestep).unwrap();
        let mut rng = Rng(29);
        for event in 0..events {
            let time = 1_000.0 * event as f64 / events as f64;
            let phase = rng.uniform();
            let dna = if phase < 0.55 {
                50_000.0
            } else if phase < 0.85 {
                50_000.0 * (1.0 + rng.uniform())
            } else {
                100_000.0
            } * (1.0 + 0.05 * rng.normal());
            let generation = (4.0 * rng.uniform()).floor();
            let dye = 100_000.0 / 2_f64.powf(generation) * (0.2 * rng.normal()).exp();
            let calcium = if time < 500.0 { 1_000.0 } else { 5_000.0 } * (1.0 + 0.1 * rng.normal());
            writer
                .write_event(&[time as f32, dna as f32, dye as f32, calcium as f32])
                .unwrap();
        }
        writer.finish().unwrap();

        let session = Session::new(SessionConfig::under(dir.join("app")));
        call(
            &session,
            "workspace.create",
            json!({ "path": dir.join("w.flowgo") }),
        );
        let report = call(&session, "samples.add", json!({ "paths": [path] }));
        let sample = report["added"][0].as_u64().unwrap();
        (session, dir, sample)
    }

    /// Both numbers of a table's row are at or over the sum the fit found.
    fn at_the_bottom(math: &Math) {
        let sum: f64 = math.tables.last().unwrap().totals[0]
            .last()
            .unwrap()
            .parse()
            .unwrap();
        let found = math
            .tables
            .iter()
            .find(|t| t.title.starts_with("The numbers"))
            .unwrap();
        for row in found.rows.iter().filter(|row| row.cells[3] != "–") {
            for cell in &row.cells[3..] {
                let moved: f64 = cell.parse().unwrap();
                assert!(moved >= sum * (1.0 - 1e-6), "{:?} {sum}", row.cells);
            }
        }
    }

    #[test]
    fn every_number_of_a_cell_cycle_can_be_redone() {
        let (session, dir, sample) = workspace("cycle");
        let checker = Checker {
            session: &session,
            redone: Cell::new(0),
        };
        for settings in [
            json!({ "model": "watson" }),
            json!({ "model": "watson", "g2_g1_ratio": 2.0, "equal_cv": true, "min": 30_000.0 }),
            json!({ "model": "dean_jett_fox", "max": 120_000.0 }),
        ] {
            let mut analysis = json!({ "sample": sample, "parameter": 1, "bins": 128 });
            for (key, value) in settings.as_object().unwrap() {
                analysis[key] = value.clone();
            }
            let result = call(&session, "platforms.cellcycle", analysis.clone());
            let check = |number: &str, value: &Value| {
                checker.check("math.cellcycle", &analysis, json!({ "number": number }), value)
            };
            for (phase, peak) in [("g1", &result["g1"]), ("g2", &result["g2"])] {
                for number in ["percent", "count", "mean", "sd", "cv"] {
                    check(&format!("{phase}_{number}"), &peak[number]);
                }
            }
            check("s_percent", &result["s_percent"]);
            check("s_count", &result["s_count"]);
            check("ratio", &result["g2_g1_ratio"]);
            check("rmsd", &result["rmsd"]);
            check("on_scale", &result["on_scale"]);
            at_the_bottom(&check("g1_mean", &result["g1"]["mean"]));
        }
        assert!(checker.redone.get() > 30, "{}", checker.redone.get());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn every_number_of_a_proliferation_model_can_be_redone() {
        let (session, dir, sample) = workspace("dye");
        let checker = Checker {
            session: &session,
            redone: Cell::new(0),
        };
        for settings in [
            json!({ "min": 1_000.0 }),
            json!({ "ratio": 0.5, "cv": 20.0, "generation0": 100_000.0, "peaks": 4, "max": 150_000.0 }),
            // One generation: nothing divided, so two of the numbers are empty.
            json!({ "peaks": 1 }),
        ] {
            let mut analysis = json!({ "sample": sample, "parameter": 2, "bins": 128 });
            for (key, value) in settings.as_object().unwrap() {
                analysis[key] = value.clone();
            }
            let result = call(&session, "platforms.proliferation", analysis.clone());
            let check =
                |number: Value, value: &Value| checker.check("math.proliferation", &analysis, number, value);
            for (at, generation) in result["generations"].as_array().unwrap().iter().enumerate() {
                for number in ["percent", "count", "mean"] {
                    check(json!({ "number": number, "generation": at }), &generation[number]);
                }
            }
            for number in [
                "division_index",
                "proliferation_index",
                "percent_divided",
                "expansion_index",
                "replication_index",
                "ratio",
                "cv",
                "rmsd",
                "on_scale",
            ] {
                check(json!({ "number": number }), &result[number]);
            }
            at_the_bottom(&check(
                json!({ "number": "count" }),
                &result["generations"][0]["count"],
            ));
        }
        assert!(checker.redone.get() > 50, "{}", checker.redone.get());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn every_number_of_a_kinetics_curve_can_be_redone() {
        let (session, dir, sample) = workspace("time");
        let checker = Checker {
            session: &session,
            redone: Cell::new(0),
        };
        let baseline = json!({ "threshold_percentile": 95.0, "threshold_range": [5.0, 40.0] });
        for (settings, baseline) in [
            (json!({ "statistic": "median" }), None),
            (json!({ "statistic": "mean", "smoothing": "gaussian" }), None),
            (
                json!({ "statistic": "percentile", "percentile": 90.0, "over_threshold_only": true }),
                Some(&baseline),
            ),
            (
                json!({ "statistic": "geometric_mean", "smoothing": "moving_average", "half_width": 3 }),
                None,
            ),
            (json!({ "statistic": "percent_over_threshold" }), Some(&baseline)),
        ] {
            let mut analysis = json!({
                "sample": sample, "parameter": 3, "bins": 40,
                "ranges": [[5.0, 40.0], [45.0, 90.0], [51.0, 52.0]],
            });
            for more in [Some(&settings), baseline].into_iter().flatten() {
                for (key, value) in more.as_object().unwrap() {
                    analysis[key] = value.clone();
                }
            }
            let result = call(&session, "platforms.kinetics", analysis.clone());
            let check =
                |number: Value, value: &Value| checker.check("math.kinetics", &analysis, number, value);
            for (at, range) in result["ranges"].as_array().unwrap().iter().enumerate() {
                for number in ["peak_t", "peak", "mean_y", "slope", "auc", "dt"] {
                    check(json!({ "number": number, "range": at }), &range[number]);
                }
            }
            for bin in [0, 20, 39] {
                check(json!({ "number": "point", "bin": bin }), &result["values"][bin]);
                check(json!({ "number": "unsmoothed", "bin": bin }), &result["raw"][bin]);
            }
            if baseline.is_some() {
                check(json!({ "number": "threshold" }), &result["threshold"]);
            }
        }
        // An open range, generation or bin that is not there is refused.
        let one = json!({ "sample": sample, "parameter": 3, "number": "peak", "range": 1 });
        assert!(dispatch(&session, "math.kinetics", one).is_err());
        assert!(checker.redone.get() > 100, "{}", checker.redone.get());
        let _ = fs::remove_dir_all(dir);
    }
}
