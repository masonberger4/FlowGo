//! Percent positive against a control, through the app's commands, on
//! made-up wells: where the gates begin, what they keep, their records, the
//! table's columns, and the assistant's tool.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use flowgo_app::assistant::call_tool;
use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use serde_json::{Value, json};

/// Writes a small FCS 3.1 file with scatter and one stain, PE.
fn write_fcs(path: &Path, plate: &str, well: &str, stain: &[f32]) {
    let bytes_of_data = stain.len() * 8;
    let text = |start: usize| {
        format!(
            "|$BEGINANALYSIS|0|$ENDANALYSIS|0|$BEGINSTEXT|0|$ENDSTEXT|0|$BEGINDATA|{start:08}|$ENDDATA|{:08}|\
             $BYTEORD|1,2,3,4|$DATATYPE|F|$MODE|L|$NEXTDATA|0|$PAR|2|$TOT|{}|$CYT|Test cytometer|\
             $PLATEID|{plate}|$WELLID|{well}|$P1B|32|$P1E|0,0|$P1N|FSC-A|$P1R|262144|\
             $P2B|32|$P2E|0,0|$P2N|B575-A|$P2S|PE|$P2R|262144|",
            start + bytes_of_data - 1,
            stain.len()
        )
    };
    let start = 58 + text(0).len();
    let text = text(start);
    let mut bytes = format!(
        "FCS3.1    {:>8}{:>8}{:>8}{:>8}{:>8}{:>8}",
        58,
        58 + text.len() - 1,
        start,
        start + bytes_of_data - 1,
        0,
        0
    )
    .into_bytes();
    bytes.extend_from_slice(text.as_bytes());
    for value in stain {
        bytes.extend_from_slice(&100_000_f32.to_le_bytes());
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    fs::write(path, bytes).unwrap();
}

/// `dim` cells in a bell around 1000, and `bright` ones up to 50,000.
fn cells(dim: usize, bright: usize) -> Vec<f32> {
    let low = (0..dim).map(|at| {
        let share = (at as f32 + 0.5) / dim as f32;
        1000.0 + 300.0 * (share / (1.0 - share)).ln()
    });
    let high = (0..bright).map(|at| 50_000.0 - 10.0 * at as f32);
    low.chain(high).collect()
}

struct Bench {
    session: Session,
    dir: PathBuf,
}

/// HeLa has a plain control in two wells, K562 one with a bright tail, and
/// Jurkat none with the same dose.
const WELLS: [(&str, &str, &str, usize, usize); 8] = [
    ("HeLa", "IgG1", "1", 1000, 0),
    ("HeLa", "IgG1", "1", 1000, 0),
    ("HeLa", "HER2", "1", 700, 300),
    ("HeLa", "HER3", "1", 1000, 0),
    ("K562", "IgG1", "1", 950, 50),
    ("K562", "HER2", "1", 500, 500),
    ("Jurkat", "HER2", "2", 500, 500),
    ("Jurkat", "IgG1", "1", 1000, 0),
];

impl Bench {
    fn new(name: &str) -> Bench {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "flowgo-positive-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mut map = "Well\tCells\tStain\tDose\n".to_owned();
        let mut paths = Vec::new();
        for (at, (cell, stain, dose, dim, bright)) in WELLS.iter().enumerate() {
            let well = format!("A{:02}", at + 1);
            let path = dir.join(format!("{well}-Sample.fcs"));
            write_fcs(&path, "P", &well, &cells(*dim, *bright));
            paths.push(path);
            map.push_str(&format!("{well}\t{cell}\t{stain}\t{dose}\n"));
        }
        let session = Session::new(SessionConfig::under(dir.join("app")));
        let bench = Bench { session, dir };
        let workspace = bench.dir.join("w.flowgo");
        bench.call("workspace.create", json!({ "path": workspace }));
        bench.call("samples.add", json!({ "paths": paths }));
        bench.tool("apply_plate_map", json!({ "text": map, "plate": "P" }));
        bench
    }

    fn call(&self, command: &str, arguments: Value) -> Value {
        match dispatch(&self.session, command, arguments) {
            Ok(Reply::Json(value)) => value,
            Ok(Reply::Frame(_)) => panic!("{command} answered with a picture"),
            Err(error) => panic!("{command}: {}", error.message),
        }
    }

    fn refused(&self, command: &str, arguments: Value) -> String {
        match dispatch(&self.session, command, arguments) {
            Err(error) => error.message,
            Ok(_) => panic!("{command} was done"),
        }
    }

    fn tool(&self, name: &str, arguments: Value) -> Value {
        let outcome = call_tool(&self.session, "mcp", name, arguments);
        assert!(!outcome.error, "{name}: {}", outcome.text);
        serde_json::from_str(&outcome.text).unwrap()
    }

    fn ids(&self) -> Vec<u64> {
        let rows = self.call("samples.list", json!({}));
        let rows = rows.as_array().unwrap().iter();
        rows.map(|row| row["id"].as_u64().unwrap()).collect()
    }

    /// The gate PE+ of each sample: its population and its percent of parent.
    fn positive(&self) -> Vec<Option<(u64, f64)>> {
        let of = |id: &u64| {
            let tree = self.call("gates.tree", json!({ "sample": id }));
            let rows = tree["populations"].as_array().unwrap();
            let row = rows.iter().find(|row| row["name"] == "PE+")?;
            Some((row["id"].as_u64()?, row["of_parent"].as_f64()?))
        };
        self.ids().iter().map(of).collect()
    }

    /// A table by condition with the median of PE among all events.
    fn table(&self) -> u64 {
        let made = self.call(
            "tables.create",
            json!({
                "name": "Results",
                "columns": [
                    { "kind": "statistic", "path": [], "stat": "median", "parameter": "B575-A" },
                    { "kind": "statistic", "path": [], "stat": "count" },
                ],
                "conditions": {
                    "by": ["Cells", "Stain", "Dose"],
                    "compare": { "column": "Stain", "control": "IgG1" },
                },
            }),
        );
        made["ids"][0].as_u64().unwrap()
    }
}

fn near(got: f64, want: f64, within: f64) {
    assert!((got - want).abs() <= within, "got {got}, want {want}");
}

#[test]
fn a_table_gets_percent_positive_beside_the_median() {
    let b = Bench::new("table");
    let table = b.table();
    let report = b.call("gates.auto.positive", json!({ "table": table }));
    assert_eq!(report["gated"], 7);
    assert_eq!(report["added"], 7);
    assert_eq!(report["columns"], 1);

    // A control keeps one percent, or the little more its axis step holds.
    let positive = b.positive();
    let share = |at: usize| positive[at].unwrap().1;
    near(share(0), 1.0, 0.8);
    near(share(1), 1.0, 0.8);
    near(share(2), 30.0, 1.0);
    near(share(3), 1.0, 0.8);
    // The K562 control has a bright tail, and only the brightest of the
    // stained cells are past it.
    assert!(share(5) < 10.0, "{}", share(5));
    assert!(positive[6].is_none());

    let preview = b.call("tables.preview", json!({ "id": table }));
    let headers: Vec<&str> = preview["headers"].as_array().unwrap()[4..]
        .iter()
        .map(|header| header.as_str().unwrap())
        .collect();
    assert!(headers[0].starts_with("Median"), "{headers:?}");
    assert!(headers[4].starts_with("PE+ | Freq. of Parent"), "{headers:?}");
    assert!(headers[8].starts_with("Count"), "{headers:?}");

    // The gates and the column are one step.
    b.call("history.undo", json!({}));
    assert!(b.positive().iter().all(Option::is_none));
    let tables = b.call("tables.list", json!({}));
    assert_eq!(tables[0]["columns"].as_array().unwrap().len(), 2);
}

#[test]
fn a_controls_bright_tail_can_be_left_out() {
    let b = Bench::new("tail");
    let table = b.table();
    let usual = b.call("gates.auto.positive", json!({ "table": table }));
    let before = b.positive();
    assert!(usual["notes"].to_string().contains("tail left out"), "{usual}");

    let report = b.call(
        "gates.auto.positive",
        json!({ "table": table, "leave_out_tail": true }),
    );
    let after = b.positive();
    // Only the gates against the control with a tail move.
    assert_eq!(after[..4], before[..4]);
    near(after[4].unwrap().1, 5.0 + 1.0, 0.8);
    near(after[5].unwrap().1, 50.0, 1.0);
    let controls = report["controls"].as_array().unwrap();
    let k562 = controls
        .iter()
        .find(|row| row["control"].as_str().unwrap().contains("K562"))
        .unwrap();
    assert_eq!(
        (k562["events"].clone(), k562["tail"].clone()),
        (json!(950), json!(50))
    );
    assert!(k562["reason"].as_str().unwrap().starts_with("5% of"), "{k562}");

    // The math says so, and has no percentile of the whole population to open.
    let id = b.ids()[5];
    let math = b.call(
        "math.gate",
        json!({ "sample": id, "population": after[5].unwrap().0 }),
    );
    assert!(
        math["formula"]
            .as_str()
            .unwrap()
            .contains("cells in its main group"),
        "{math}"
    );
    let inputs = math["inputs"].as_array().unwrap();
    let input = |name: &str| {
        inputs
            .iter()
            .find(|input| input["name"].as_str().unwrap().contains(name))
            .unwrap()
    };
    assert_eq!(input("Its cells")["value"], "1000");
    assert_eq!(input("Left out")["value"], "50");
    assert!(input("99th percentile")["open"].is_null());
}

#[test]
fn placing_again_moves_the_gates_it_placed_and_no_other() {
    let b = Bench::new("again");
    let ids = b.ids();
    let ask = |percentile: f64| {
        let conditions =
            json!({ "by": ["Cells", "Stain"], "compare": { "column": "Stain", "control": "IgG1" } });
        b.call(
            "gates.auto.positive",
            json!({ "samples": ids, "conditions": conditions, "percentile": percentile }),
        )
    };
    assert_eq!(ask(99.0)["added"], 8);
    let first = b.positive();
    let same = ask(99.0);
    assert_eq!((&same["done"], &same["moved"]), (&json!(false), &json!(8)));

    // Another percentile moves them under their own ids.
    let moved = ask(90.0);
    assert_eq!((&moved["done"], &moved["added"]), (&json!(true), &json!(0)));
    let now = b.positive();
    assert_eq!(now[0].unwrap().0, first[0].unwrap().0);
    near(now[0].unwrap().1, 10.0, 3.0);

    // One a person moved stays where it was put.
    let own = now[3].unwrap().0;
    b.call(
        "gates.edit",
        json!({ "sample": ids[3], "edits": [{ "id": own, "gate": { "type": "range", "x": 1, "range": { "min": 700.0 } } }] }),
    );
    let after = ask(99.0);
    assert_eq!(after["gated"], 7);
    assert!(
        after["skipped"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("left as it is")
    );
    near(b.positive()[3].unwrap().1, 73.0, 3.0);

    // Nor is a gate of that name drawn by hand taken over.
    b.call("gates.remove", json!({ "sample": ids[3], "ids": [own] }));
    b.call(
        "gates.add",
        json!({ "sample": ids[3], "name": "PE+", "gate": { "type": "range", "x": 1, "range": { "min": 600.0 } } }),
    );
    assert_eq!(ask(99.0)["gated"], 7);
}

#[test]
fn a_gate_says_which_control_placed_it() {
    let b = Bench::new("record");
    let ids = b.ids();
    let table = b.table();
    let report = b.call("gates.auto.positive", json!({ "table": table }));
    let positive = b.positive();
    let math = |at: usize| {
        let population = positive[at].unwrap().0;
        b.call(
            "math.gate",
            json!({ "sample": ids[at], "population": population }),
        )
    };
    let text = |math: &Value| math.to_string();

    // The two wells of the control are one, so no single number stands
    // behind the percentile.
    let hela = math(2);
    assert!(
        hela["formula"]
            .as_str()
            .unwrap()
            .contains("99th percentile of the control (HeLa · IgG1 · 1)")
    );
    assert!(text(&hela).contains("A01-Sample.fcs, A02-Sample.fcs"));
    assert!(text(&hela).contains("\"2000\""));
    assert!(!text(&hela).contains("math.stat\",\"stat\":\"percentile"));
    assert!(!text(&hela).contains("keeps other events"), "{hela}");

    // K562 has one, whose own math gives the same number.
    let k562 = math(5);
    let inputs = k562["inputs"].as_array().unwrap();
    let begins = inputs
        .iter()
        .find(|input| input["name"].as_str().unwrap().ends_with("where the gate begins"))
        .unwrap();
    let open = b.call(
        begins["open"]["command"].as_str().unwrap(),
        begins["open"]["args"].clone(),
    );
    let shown = |value: &Value| value.as_str().unwrap().parse::<f64>().unwrap();
    near(shown(&open["result"]), shown(&begins["value"]), 1e-6);

    // Its tail is told in the reply and in both records, and marks only the
    // control itself.
    let notes = report["notes"].to_string();
    assert!(
        notes.contains("Of the 3 controls, 1 with a bright tail"),
        "{notes}"
    );
    assert!(text(&k562).contains("5% of the control's cells are far brighter"));
    let doubtful = b.call("gates.doubtful", json!({}));
    let marked: Vec<u64> = doubtful
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["sample"].as_u64().unwrap())
        .collect();
    assert_eq!(marked, [ids[4]]);
}

#[test]
fn a_sample_without_a_control_is_told_how_to_get_one() {
    let b = Bench::new("alone");
    let table = b.table();
    let report = b.call("gates.auto.positive", json!({ "table": table }));
    let notes = report["notes"].to_string();
    assert!(
        notes.contains(
            "1 sample got no gate. No sample with IgG1 has the same Cells and Dose. They are: A07-Sample.fcs."
        ),
        "{notes}"
    );
    assert!(
        notes.contains(
            "If a control need not have the same Dose, 1 of the 1 samples without one would have one."
        ),
        "{notes}"
    );

    // A stain can have a control of its own, or none.
    let ids = b.ids();
    let conditions = json!({
        "by": ["Cells", "Stain"],
        "compare": { "column": "Stain", "control": "IgG1", "controls": { "HER3": null } },
    });
    let report = b.call(
        "gates.auto.positive",
        json!({ "samples": ids[..4], "conditions": conditions, "path": [] }),
    );
    assert_eq!(report["gated"], 3);
    assert!(report["notes"].to_string().contains("set to have no control"));
}

#[test]
fn what_cannot_be_done_is_refused() {
    let b = Bench::new("refused");
    let ids = b.ids();
    let by = json!({ "by": ["Cells", "Stain"] });
    let refused = b.refused("gates.auto.positive", json!({ "samples": ids, "conditions": by }));
    assert!(refused.contains("needs a control"), "{refused}");
    let compare = json!({ "by": ["Stain"], "compare": { "column": "Stain", "control": "IgG1" } });
    let ask = |more: (&str, Value)| {
        let mut arguments = json!({ "samples": ids, "conditions": compare });
        arguments[more.0] = more.1;
        b.refused("gates.auto.positive", arguments)
    };
    assert!(ask(("percentile", json!(100))).contains("percentile"));
    assert!(ask(("parameters", json!(["Nope"]))).contains("Nope"));
    // Each control has 1000 or 2000 cells, too few for this one.
    let report = b.call(
        "gates.auto.positive",
        json!({ "samples": ids[4..6], "conditions": compare, "percentile": 99.99 }),
    );
    assert_eq!(report["gated"], 0);
    assert!(report["notes"].to_string().contains("fewer than 10000 cells"));
}

#[test]
fn an_assistant_gets_the_percentage_beside_the_median() {
    let b = Bench::new("tool");
    let ids = b.ids();
    // A population to count in: nearly all the cells.
    for id in &ids {
        b.call(
            "gates.add",
            json!({ "sample": id, "name": "Live", "gate": { "type": "range", "x": 1, "range": { "min": -5000.0 } } }),
        );
    }
    let outcome = call_tool(&b.session, "mcp", "gate_positive", json!({ "plate": "P" }));
    assert!(
        outcome.error && outcome.text.contains("Ask the person"),
        "{}",
        outcome.text
    );
    let done = b.tool(
        "gate_positive",
        json!({ "plate": "P", "control_column": "Stain", "control": "IgG1", "within": ["Cells"] }),
    );
    assert_eq!(done["inside"], "Live");
    assert_eq!(done["populations"], json!(["Live/PE+"]));
    assert_eq!(done["gated"], 8);
    assert_eq!(done["doubtful_controls"], 1);

    // Again, Live is still the population the cells are counted in.
    let again = b.tool(
        "gate_positive",
        json!({ "plate": "P", "control_column": "stain", "control": "IgG1", "within": ["Cells"], "stains": ["PE"] }),
    );
    assert_eq!(
        (&again["inside"], &again["gates_added"]),
        (&json!("Live"), &json!(0))
    );

    let table = b.tool("results_table", json!({ "plate": "P" }));
    assert_eq!(table["percent_positive"], json!(["Live/PE+"]));
    let page = b.tool("preview_table", json!({ "id": table["table"], "plate": "P" }));
    let headers: Vec<&str> = page["headers"].as_array().unwrap()[3..]
        .iter()
        .map(|header| header.as_str().unwrap())
        .collect();
    assert_eq!(
        headers,
        [
            "Live | Count",
            "Live | Freq. of Parent",
            "Live | Median (B575-A)",
            "Live/PE+ | Freq. of Parent"
        ]
    );
    // The few positive cells of a control are no reason to look at it.
    let check = b.tool("check_plate", json!({ "plate": "P" }));
    assert_eq!(check["few_events"]["count"], 0);
}
