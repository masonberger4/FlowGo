//! Reads a case file made by `tools/reference/gating/wsp_cases.py` and
//! compares what the engine computes with what FlowJo stored. Shared by
//! the private tests of `flowgo-gate` (events held in memory) and
//! `flowgo-analysis` (events read from the event cache).

#![allow(
    missing_docs,
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic
)]

use std::collections::BTreeMap;

use std::fs::File;

use flowgo_fcs::FcsFile;
use flowgo_gate::{
    BiexSettings, Evaluation, EventSource, Gate, GatingTree, Interval, PopulationId, Scale, Scales,
    StatRequest, Statistic,
};
use serde_json::Value;

/// One sample of a case file, ready to be gated.
pub struct Sample<'a> {
    pub name: &'a str,
    pub file: &'a FcsFile<File>,
    /// The FCS columns in use. The engine's parameter ids are positions in
    /// this list.
    pub used: &'a [usize],
    /// The cytometer's FlowJo rescale.
    pub rescale: f64,
    pub tree: &'a GatingTree,
    pub scales: &'a Scales,
}

/// How a test gates a sample: it returns the evaluation, and the source
/// the statistics are then read from.
pub type Gating<'a> = dyn FnMut(&Sample<'_>) -> Result<(Evaluation, Box<dyn EventSource>), String> + 'a;

/// How closely a statistic must agree with the value FlowJo stored, when
/// the engine does not claim FlowJo's digits for it.
const TOLERANCE: f64 = 1e-6;

/// Whether `value` is the number FlowJo wrote as `text` in the workspace.
///
/// FlowJo writes a single-precision statistic below 100,000 to 9 decimals,
/// ties to even, without trailing zeros. From 100,000 up it writes 16
/// digits, and the engine's value is the double nearest them
/// (`flowgo_gate::flowjo_stored_value`).
fn same_as_stored(value: f64, text: &str) -> bool {
    if value.abs() < 1e5 {
        let written = format!("{value:.9}");
        written.trim_end_matches('0').trim_end_matches('.') == text
    } else {
        text.parse::<f64>().is_ok_and(|stored| stored == value)
    }
}

#[derive(Default)]
struct Tally {
    samples: usize,
    gates: usize,
    gates_exact: usize,
    /// Per statistic name: compared, equal to FlowJo's digits, within
    /// tolerance, worst relative error.
    statistics: BTreeMap<String, (usize, usize, usize, f64)>,
    /// Things the engine has no rule for, by kind.
    skipped: BTreeMap<String, usize>,
    problems: Vec<String>,
}

fn number(value: &Value) -> Option<f64> {
    value.as_f64()
}

fn scale_of(value: &Value) -> Option<Scale> {
    match value["kind"].as_str()? {
        "linear" => Scale::linear(number(&value["min"])?, number(&value["max"])?).ok(),
        "biex" => Scale::biex(BiexSettings {
            pos: number(&value["pos"])?,
            neg: number(&value["neg"])?,
            width_basis: number(&value["width"])?,
            max_range: number(&value["max"])?,
        })
        .ok(),
        _ => None,
    }
}

fn gate_of(value: &Value, x: usize, y: Option<usize>) -> Option<Gate> {
    let interval = |min: &str, max: &str| Interval {
        min: number(&value[min]),
        max: number(&value[max]),
        max_inclusive: true,
    };
    let point = |p: &Value| Some([number(&p[0])?, number(&p[1])?]);
    let gate = match (value["type"].as_str()?, y) {
        ("polygon", Some(y)) => {
            let vertices = value["vertices"]
                .as_array()?
                .iter()
                .map(point)
                .collect::<Option<Vec<_>>>()?;
            Gate::polygon(x, y, vertices)
        }
        ("rectangle", Some(y)) => {
            Gate::rectangle(x, y, interval("x_min", "x_max"), interval("y_min", "y_max"))
        }
        ("rectangle", None) => Gate::range(x, interval("x_min", "x_max")),
        ("ellipse", Some(y)) => {
            let foci = value["foci"].as_array()?;
            Gate::ellipse(
                x,
                y,
                [point(foci.first()?)?, point(foci.get(1)?)?],
                number(&value["distance"])?,
            )
        }
        _ => return None,
    };
    let mut gate = gate.with_resolution(u32::try_from(value["resolution"].as_u64()?).ok()?);
    gate.inverted = value["inverted"].as_bool()?;
    Some(gate)
}

fn statistic_of(value: &Value, parameter: Option<usize>) -> Option<Statistic> {
    Some(match (value["name"].as_str()?, parameter) {
        ("Count", _) => Statistic::Count,
        ("Freq. of Parent", _) => Statistic::FreqOfParent,
        ("Freq. of Grandparent", _) => Statistic::FreqOfGrandparent,
        ("Freq. of Total", _) => Statistic::FreqOfTotal,
        ("Geometric Mean", Some(p)) => Statistic::GeometricMean(p),
        ("Mean", Some(p)) => Statistic::Mean(p),
        ("Median", Some(p)) => Statistic::Median(p),
        ("Mode", Some(p)) => Statistic::Mode(p),
        ("SD", Some(p)) => Statistic::Sd(p),
        ("CV", Some(p)) => Statistic::Cv(p),
        ("Robust SD", Some(p)) => Statistic::RobustSd(p),
        ("Robust CV", Some(p)) => Statistic::RobustCv(p),
        ("Median Abs Dev", Some(p)) => Statistic::MedianAbsDev(p),
        ("Percentile", Some(p)) => Statistic::Percentile(p, number(&value["percent"])?),
        _ => return None,
    })
}

/// The FCS columns a sample's gates and statistics name. The engine's
/// parameter ids are positions in `used`.
struct Parameters<'a> {
    column_of: &'a dyn Fn(&str) -> Option<usize>,
    sample: &'a Value,
    used: Vec<usize>,
    scales: Scales,
}

impl Parameters<'_> {
    fn id(&mut self, name: &Value) -> Option<usize> {
        let name = name.as_str()?;
        let column = (self.column_of)(name)?;
        let id = self.used.iter().position(|c| *c == column).unwrap_or_else(|| {
            self.used.push(column);
            self.used.len() - 1
        });
        if let Some(scale) = scale_of(&self.sample["scales"][name]) {
            self.scales.set(id, scale);
        }
        Some(id)
    }
}

/// A statistic to compute, its name, FlowJo's value and FlowJo's text.
type Wanted<'a> = Vec<(StatRequest, &'a str, f64, Option<&'a str>)>;

fn note_statistics<'a>(
    owner: Option<PopulationId>,
    list: &'a Value,
    parameters: &mut Parameters,
    wanted: &mut Wanted<'a>,
    tally: &mut Tally,
) {
    for stat in list.as_array().into_iter().flatten() {
        let label = stat["name"].as_str().unwrap_or("?");
        let parameter = parameters.id(&stat["parameter"]);
        match statistic_of(stat, parameter).zip(number(&stat["value"])) {
            Some((statistic, value)) => wanted.push((
                StatRequest {
                    population: owner,
                    statistic,
                },
                label,
                value,
                stat["text"].as_str(),
            )),
            None => *tally.skipped.entry(format!("statistic {label}")).or_default() += 1,
        }
    }
}

fn check_sample(sample: &Value, tally: &mut Tally, gating: &mut Gating<'_>) -> Result<(), String> {
    let name = sample["name"].as_str().unwrap_or("?");
    let file =
        FcsFile::open(sample["fcs"].as_str().ok_or("no FCS path")?).map_err(|e| format!("{name}: {e}"))?;
    let rescale = number(&sample["rescale"]).unwrap_or(1.0);
    let populations = sample["populations"].as_array().ok_or("no populations")?;
    let column_of = |name: &str| file.parameter_index(name);
    let mut parameters = Parameters {
        column_of: &column_of,
        sample,
        used: Vec::new(),
        scales: Scales::new(),
    };

    let mut tree = GatingTree::new();
    let mut ids: BTreeMap<&str, PopulationId> = BTreeMap::new();
    let mut expected: Vec<(PopulationId, &str, u64)> = Vec::new();
    let mut requests: Wanted = Vec::new();

    note_statistics(None, &sample["statistics"], &mut parameters, &mut requests, tally);
    for (at, population) in populations.iter().enumerate() {
        let path = population["path"].as_str().ok_or("no path")?;
        let parent = match population["parent"].as_str() {
            Some(parent) => match ids.get(parent) {
                Some(id) => Some(*id),
                // Its parent was skipped, so it cannot be evaluated either.
                None => {
                    *tally
                        .skipped
                        .entry("population under a skipped gate".into())
                        .or_default() += 1;
                    continue;
                }
            },
            None => None,
        };
        let definition = &population["gate"];
        let x = parameters.id(&definition["x"]);
        let y = parameters.id(&definition["y"]);
        let id = PopulationId(at as u64);
        let usable = x
            .and_then(|x| gate_of(definition, x, y))
            .filter(|gate| gate.prepare(&parameters.scales).is_ok())
            .is_some_and(|gate| tree.add_gate(id, path, parent, gate).is_ok());
        if !usable {
            let kind = definition["type"].as_str().unwrap_or("none");
            *tally
                .skipped
                .entry(format!("gate {kind} or its axis scale"))
                .or_default() += 1;
            continue;
        }
        ids.insert(path, id);
        expected.push((id, path, population["count"].as_u64().ok_or("no count")?));
        note_statistics(
            Some(id),
            &population["statistics"],
            &mut parameters,
            &mut requests,
            tally,
        );
    }
    let Parameters { used, scales, .. } = parameters;

    let (evaluation, mut source) = gating(&Sample {
        name,
        file: &file,
        used: &used,
        rescale,
        tree: &tree,
        scales: &scales,
    })
    .map_err(|e| format!("{name}: {e}"))?;

    tally.samples += 1;
    if sample["events"].as_u64() != Some(evaluation.event_count()) {
        tally.problems.push(format!(
            "{name}: {} events, FlowJo has {}",
            evaluation.event_count(),
            sample["events"]
        ));
    }
    for (id, path, want) in expected {
        let got = evaluation.count(id).unwrap_or(0);
        tally.gates += 1;
        if got == want {
            tally.gates_exact += 1;
        } else {
            tally
                .problems
                .push(format!("{name} {path}: count {got}, FlowJo has {want}"));
        }
    }

    let asked: Vec<StatRequest> = requests.iter().map(|(request, ..)| *request).collect();
    let got = evaluation
        .statistics(&tree, &scales, &mut *source, &asked)
        .map_err(|e| format!("{name}: {e}"))?;
    for ((request, label, want, text), got) in requests.iter().zip(got) {
        let got = got.unwrap_or(f64::NAN);
        let error = ((got - want) / want).abs();
        let close = error <= TOLERANCE;
        let exact = text.is_some_and(|text| same_as_stored(got, text));
        // The geometric mean claims FlowJo's digits. A case file written
        // before the text was kept can only be held to the tolerance.
        let must_be_exact = matches!(request.statistic, Statistic::GeometricMean(_)) && text.is_some();
        let entry = tally
            .statistics
            .entry((*label).to_owned())
            .or_insert((0, 0, 0, 0.0));
        entry.0 += 1;
        entry.1 += usize::from(exact);
        entry.2 += usize::from(close);
        if must_be_exact && !exact {
            let text = text.unwrap_or("?");
            tally
                .problems
                .push(format!("{name}: {label} {got}, FlowJo wrote {text}"));
        } else if !must_be_exact && !close {
            tally
                .problems
                .push(format!("{name}: {label} {got}, FlowJo has {want}"));
        }
        entry.3 = if error.is_nan() {
            f64::INFINITY
        } else {
            entry.3.max(error)
        };
    }
    Ok(())
}

/// Gates every sample of the case file named by `FLOWGO_GATE_CASES` with
/// `gating` and compares the counts and statistics with FlowJo's. Does
/// nothing when the variable is not set.
pub fn run(gating: &mut Gating<'_>) {
    let Some(path) = std::env::var_os("FLOWGO_GATE_CASES") else {
        eprintln!("FLOWGO_GATE_CASES is not set: no private workspaces checked");
        return;
    };
    let text = std::fs::read_to_string(&path).expect("read the case file");
    let cases: Value = serde_json::from_str(&text).expect("parse the case file");

    let mut failed = false;
    for set in cases["sets"].as_array().expect("sets") {
        let mut tally = Tally::default();
        for sample in set["samples"].as_array().expect("samples") {
            if let Err(problem) = check_sample(sample, &mut tally, gating) {
                tally.problems.push(problem);
            }
        }
        println!(
            "{}: {} samples, gate counts equal to FlowJo's {} of {}",
            set["label"].as_str().unwrap_or("?"),
            tally.samples,
            tally.gates_exact,
            tally.gates
        );
        for (name, (compared, exact, close, worst)) in &tally.statistics {
            println!(
                "  {name}: {exact} of {compared} equal to the digits FlowJo wrote, {close} within {TOLERANCE:e} (worst {worst:.1e})"
            );
        }
        for (what, count) in &tally.skipped {
            println!("  not checked, no rule yet: {what} ({count})");
        }
        for problem in tally.problems.iter().take(20) {
            println!("  MISMATCH {problem}");
        }
        failed |= !tally.problems.is_empty() || tally.samples == 0;
    }
    assert!(!failed, "the engine disagrees with FlowJo, see the lines above");
}
