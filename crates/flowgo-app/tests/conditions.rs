//! Tables by condition through the app's commands, on made-up wells: rows,
//! means and controls against numbers worked out by hand, their math, the
//! files written, and the assistant's tools.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use calamine::{Data, Reader, open_workbook_auto};
use flowgo_app::assistant::call_tool;
use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use serde_json::{Value, json};

/// Writes a small FCS 3.1 file whose events differ by `seed`.
fn write_fcs(path: &Path, plate: &str, well: &str, seed: u32) {
    const EVENTS: usize = 20;
    let text = |start: usize| {
        format!(
            "|$BEGINANALYSIS|0|$ENDANALYSIS|0|$BEGINSTEXT|0|$ENDSTEXT|0|$BEGINDATA|{start:08}|$ENDDATA|{:08}|\
             $BYTEORD|1,2,3,4|$DATATYPE|F|$MODE|L|$NEXTDATA|0|$PAR|1|$TOT|{EVENTS}|$CYT|Test cytometer|\
             $PLATEID|{plate}|$WELLID|{well}|$P1B|32|$P1E|0,0|$P1N|FSC-A|$P1R|262144|",
            start + EVENTS * 4 - 1
        )
    };
    let start = 58 + text(0).len();
    let text = text(start);
    let mut bytes = format!(
        "FCS3.1    {:>8}{:>8}{:>8}{:>8}{:>8}{:>8}",
        58,
        58 + text.len() - 1,
        start,
        start + EVENTS * 4 - 1,
        0,
        0
    )
    .into_bytes();
    bytes.extend_from_slice(text.as_bytes());
    for event in 0..EVENTS as u32 {
        bytes.extend_from_slice(&((seed * 1_000 + event) as f32).to_le_bytes());
    }
    fs::write(path, bytes).unwrap();
}

struct Bench {
    session: Session,
    dir: PathBuf,
}

/// Two cell lines by three stains. HeLa has two wells of each, K562 one and
/// no IgG2a. The well A9 holds nothing. The median of the well made with
/// seed n is n * 1000 + 9.5.
const MAP: &str = "Well\tCells\tStain\tDose\n\
    A1\tHeLa\tIgG1\t10\nA2\tHeLa\tIgG1\t2\n\
    A3\tHeLa\tHER2\t10\nA4\tHeLa\tHER2\t2\n\
    A5\tHeLa\tIgG2a\t10\nA6\tHeLa\tHER3\t10\n\
    A7\tK562\tIgG1\t10\nA8\tK562\tHER3\t10\n";

fn bench(name: &str) -> Bench {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "flowgo-conditions-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let paths: Vec<PathBuf> = (1..=9)
        .map(|at| {
            let path = dir.join(format!("A{at:02}-Sample.fcs"));
            write_fcs(&path, "P", &format!("A{at:02}"), at);
            path
        })
        .collect();
    let bench = Bench {
        session: Session::new(SessionConfig::under(dir.join("app"))),
        dir,
    };
    bench.call("workspace.create", json!({ "path": bench.dir.join("w.flowgo") }));
    bench.call("samples.add", json!({ "paths": paths }));
    bench.call("platemap.apply", json!({ "text": MAP }));
    bench
}

impl Bench {
    fn call(&self, command: &str, arguments: Value) -> Value {
        match dispatch(&self.session, command, arguments) {
            Ok(Reply::Json(value)) => value,
            other => panic!("{command} gave {other:?}"),
        }
    }

    fn refused(&self, command: &str, arguments: Value) -> String {
        match dispatch(&self.session, command, arguments) {
            Err(error) => {
                assert!(error.message.ends_with('.'), "not a sentence: {}", error.message);
                error.message
            }
            Ok(reply) => panic!("{command} should fail, gave {reply:?}"),
        }
    }

    fn table(&self, columns: Value, conditions: Value) -> u64 {
        let arguments = json!({ "columns": columns, "conditions": conditions });
        self.call("tables.create", arguments)["ids"][0].as_u64().unwrap()
    }

    fn preview(&self, id: u64) -> Value {
        self.call("tables.preview", json!({ "id": id }))
    }

    /// An export's sheet, as text.
    fn sheet(&self, path: &Path, name: &str) -> Vec<Vec<String>> {
        let mut book = open_workbook_auto(path).unwrap();
        let sheet = book.worksheet_range(name).unwrap();
        sheet
            .rows()
            .map(|row| {
                let text = |cell: &Data| cell.to_string();
                row.iter().map(text).collect()
            })
            .collect()
    }
}

fn median() -> Value {
    json!({ "kind": "statistic", "path": [], "stat": "median", "parameter": "FSC-A" })
}

fn cells(preview: &Value) -> Vec<Vec<&str>> {
    let rows = preview["rows"].as_array().unwrap().iter();
    rows.map(|row| {
        let cells = row["cells"].as_array().unwrap().iter();
        cells.map(|cell| cell.as_str().unwrap()).collect()
    })
    .collect()
}

#[test]
fn wells_that_hold_the_same_are_one_row_against_their_control() {
    let b = bench("rows");
    let id = b.table(
        json!([median()]),
        json!({ "by": ["Cells", "Stain"], "compare": {
            "column": "Stain", "control": "IgG1", "controls": { "HER3": "IgG2a" }
        } }),
    );
    let preview = b.preview(id);
    assert_eq!(
        preview["headers"],
        json!([
            "Cells",
            "Stain",
            "Control",
            "Median (FSC-A) | Mean",
            "Median (FSC-A) | SD",
            "Median (FSC-A) | n",
            "Median (FSC-A) | Ratio to control"
        ])
    );
    // 3509.5 / 1509.5 is 2.325, and the SD of two wells 1000 apart is 707.1.
    assert_eq!(
        cells(&preview),
        [
            ["HeLa", "IgG1", "IgG1", "1510", "707", "2", "1.00"],
            ["HeLa", "HER2", "IgG1", "3510", "707", "2", "2.32"],
            ["HeLa", "IgG2a", "IgG2a", "5010", "", "1", "1.00"],
            ["HeLa", "HER3", "IgG2a", "6010", "", "1", "1.20"],
            ["K562", "IgG1", "IgG1", "7010", "", "1", "1.00"],
            ["K562", "HER3", "IgG2a", "8010", "", "1", ""],
        ]
    );
    let problems = preview["problems"].to_string();
    assert!(
        problems.contains("1 sample holds no Cells or Stain, so it is in no row."),
        "{problems}"
    );
    assert!(
        problems.contains("No sample with IgG2a matches 1 of the conditions, so it has nothing to be compared with: K562 · HER3.")
    );

    // Undo takes the table back whole, and a changed table keeps its rows.
    let table = b.call("tables.list", json!({}))[0].clone();
    assert_eq!(table["conditions"]["compare"]["as"], "ratio");
    let mut changed = table.clone();
    changed["conditions"]["compare"]["as"] = json!("difference");
    changed["conditions"]["compare"]["controls"] = json!({ "HER3": null });
    b.call("tables.update", json!({ "id": id, "table": changed }));
    let preview = b.preview(id);
    assert_eq!(preview["headers"][6], "Median (FSC-A) | Difference from control");
    assert_eq!(cells(&preview)[1][6], "2000");
    assert_eq!(cells(&preview)[3][2..], ["", "6010", "", "1", ""]);
    // IgG2a is no longer anyone's control, so it is a stain like the others.
    assert_eq!(cells(&preview)[2][2], "IgG1");

    // Without conditions there is a row per sample again, with Mean and SD.
    changed["conditions"] = json!({ "by": [] });
    b.call("tables.update", json!({ "id": id, "table": changed }));
    let preview = b.preview(id);
    assert_eq!(preview["rows"].as_array().unwrap().len(), 11);
    assert!(preview.get("places").is_none());
}

#[test]
fn a_dose_goes_by_size_and_its_control_can_be_any_dose() {
    let b = bench("dose");
    let compare = |within: Value| {
        json!({ "by": ["Stain", "Dose"], "compare": {
            "column": "Stain", "control": "IgG1", "within": within
        } })
    };
    let doubled =
        json!({ "kind": "formula", "formula": "<Cell column=\"Median (FSC-A)\"/>*2", "rename": "Twice" });
    let well = json!({ "kind": "keyword", "name": "$WELLID" });
    let mut hidden = median();
    hidden["hidden"] = json!(true);
    let columns = json!([well, hidden, doubled]);
    let id = b.table(columns.clone(), compare(json!(["Dose"])));
    let preview = b.preview(id);
    // IgG1 at 10 is A1 and A7 (mean 4009.5), at 2 it is A2.
    assert_eq!(
        cells(&preview)[..4],
        [
            ["IgG1", "2", "IgG1", "A02", "4019", "", "1", "1.00"],
            ["IgG1", "10", "IgG1", "A01, A07", "8019", "8485", "2", "1.00"],
            ["HER2", "2", "IgG1", "A04", "8019", "", "1", "2.00"],
            ["HER2", "10", "IgG1", "A03", "6019", "", "1", "0.75"],
        ]
    );
    // With nothing in common, the control is every IgG1 well.
    let id = b.table(columns, compare(json!([])));
    assert_eq!(cells(&b.preview(id))[2][7], "1.20");
}

#[test]
fn every_number_opens_to_its_math() {
    let b = bench("math");
    let id = b.table(
        json!([median()]),
        json!({ "by": ["Cells", "Stain"], "compare": { "column": "Stain", "control": "IgG1" } }),
    );
    let preview = b.preview(id);
    let math = |part: &str, holds: &Value| {
        b.call(
            "math.condition",
            json!({ "id": id, "column": 0, "part": part, "values": holds }),
        )
    };
    let mut seen = 0;
    for row in preview["rows"].as_array().unwrap() {
        for (place, cell) in preview["places"]
            .as_array()
            .unwrap()
            .iter()
            .zip(row["cells"].as_array().unwrap())
        {
            let part = place["part"].as_str().unwrap();
            if !["mean", "sd", "n", "compare"].contains(&part) || cell == "" {
                continue;
            }
            let math = math(part, &row["holds"]);
            let last = math["steps"].as_array().unwrap().last();
            let shown = last.map_or(&math["result"], |step| &step["result"]);
            assert_eq!(shown, cell, "{part} of {}", row["label"]);
            seen += 1;
        }
    }
    assert_eq!(seen, 6 * 3 + 2);

    // The ratio opens to the control's mean, and that to its wells.
    let ratio = math("compare", &json!(["HeLa", "HER2"]));
    assert_eq!(ratio["inputs"][1]["name"], "Mean of the control, HeLa · IgG1");
    assert_eq!(ratio["inputs"][1]["value"], "1509.5");
    let open = &ratio["inputs"][1]["open"];
    let mean = b.call(open["command"].as_str().unwrap(), open["args"].clone());
    assert_eq!(mean["result"], "1509.5");
    assert_eq!(mean["inputs"][1]["value"], "2009.5");
    let open = &mean["inputs"][1]["open"];
    let well = b.call(open["command"].as_str().unwrap(), open["args"].clone());
    assert_eq!(well["result"], "2009.5");
    // One well has no SD, and the math says so.
    let sd = math("sd", &json!(["K562", "IgG1"]));
    assert_eq!(sd["result"], Value::Null);
    assert!(sd["notes"][0].as_str().unwrap().contains("One well"));
}

#[test]
fn exports_hold_full_numbers_the_wells_and_the_math() {
    let b = bench("export");
    let id = b.table(
        json!([median(), { "kind": "statistic", "path": [], "stat": "count" }]),
        json!({ "by": ["Cells", "Stain"], "compare": { "column": "Stain", "control": "IgG1" } }),
    );
    let path = b.dir.join("out.xlsx");
    let report = b.call("tables.export", json!({ "id": id, "path": path, "math": true }));
    assert_eq!(report["rows"], 6);
    let table = b.sheet(&path, "Sheet0");
    // The count is not compared, unless that is asked for.
    assert_eq!(table[0].len(), 10);
    assert_eq!(table[0][9], "Count | n");
    let ratio: f64 = table[2][6].parse().unwrap();
    assert!((ratio - 3509.5 / 1509.5).abs() < 1e-12);
    assert_eq!(table[1][3], "1509.5");
    let wells = b.sheet(&path, "Wells");
    assert_eq!(wells.len(), 9);
    assert_eq!(wells[2][..4], ["A02-Sample.fcs", "HeLa", "IgG1", "2009.5"]);
    let math = b.sheet(&path, "Math");
    assert_eq!(math[0][0], "Condition");
    let found = math.iter().any(|row| {
        row[0] == "HeLa · HER2" && row[2] == "Step" && row[4] == "3509.5 ÷ 1509.5" && row[5] == table[2][6]
    });
    assert!(found, "{math:?}");

    // For Tableau, a row per condition and statistic.
    let path = b.dir.join("long.csv");
    let report = b.call(
        "tables.export",
        json!({ "id": id, "path": path, "layout": "tableau" }),
    );
    assert_eq!(report["rows"], 12);
    let text = fs::read_to_string(&path).unwrap();
    let mut lines = text.lines();
    assert_eq!(
        lines.next().unwrap().trim_start_matches('\u{feff}'),
        "Cells,Stain,Control,Population,Population Path,Statistic,Parameter,Measure,Mean,SD,n,Ratio to control,Off scale %,Off scale limit,Ratio to control | Off scale limit"
    );
    assert_eq!(
        lines.nth(1).unwrap(),
        "HeLa,IgG1,IgG1,All events,,Count,,Count,20,0,2,,,,"
    );

    let counts = json!({ "kind": "statistic", "path": [], "stat": "count" });
    let by = |counts: bool| json!({ "by": ["Cells", "Stain"], "compare": { "column": "Stain", "control": "IgG1", "counts": counts } });
    let preview = b.preview(b.table(json!([counts]), by(true)));
    assert_eq!(preview["headers"][6], "Count | Ratio to control");
    assert!(!preview["problems"].to_string().contains("only counts"));
    let preview = b.preview(b.table(json!([counts]), by(false)));
    assert_eq!(preview["headers"].as_array().unwrap().len(), 6);
    assert!(
        preview["problems"]
            .to_string()
            .contains("only counts and percentages")
    );
}

#[test]
fn a_ratio_to_nothing_is_left_empty_and_bad_input_is_refused() {
    let b = bench("refused");
    // The second formula is zero for the control's wells.
    let zero = json!({ "kind": "formula", "formula": "<Cell column=\"Median (FSC-A)\"/> - 1009.5", "rename": "Less" });
    let id = b.table(
        json!([median(), zero]),
        json!({ "by": ["Dose", "Stain", "Cells"], "compare": { "column": "Stain", "control": "IgG1" } }),
    );
    let preview = b.preview(id);
    let row = cells(&preview)
        .into_iter()
        .find(|row| row[..3] == ["10", "HER2", "HeLa"])
        .unwrap();
    assert_eq!(row[8..], ["2000", "", "1", ""]);
    assert!(preview["problems"].to_string().contains("not above zero"));

    // This one is below zero for HER2 at 2, whose control A2 is above it.
    let below = json!({ "kind": "formula", "formula": "3009.5 - <Cell column=\"Median (FSC-A)\"/>", "rename": "Below" });
    let compare = |how: &str| json!({ "by": ["Dose", "Stain", "Cells"], "compare": { "column": "Stain", "control": "IgG1", "as": how } });
    let id = b.table(json!([median(), below.clone()]), compare("ratio"));
    let preview = b.preview(id);
    let row = |preview: &Value| {
        let rows = cells(preview).into_iter();
        let mut rows = rows.filter(|row| row[..3] == ["2", "HER2", "HeLa"]);
        let row = rows.next().unwrap();
        row[8..].iter().map(|cell| (*cell).to_owned()).collect::<Vec<_>>()
    };
    assert_eq!(row(&preview), ["-1000", "", "1", ""]);
    let problems = preview["problems"].to_string();
    assert!(
        problems.contains("Below has no ratio in 3 of the conditions, because the condition's own mean is below zero. Use the difference. They are: 2 · HER2 · HeLa; 10 · "),
        "{problems}"
    );
    let math = b.call(
        "math.condition",
        json!({ "id": id, "column": 1, "part": "compare", "values": ["2", "HER2", "HeLa"] }),
    );
    assert_eq!(math["result"], Value::Null);
    assert!(math["notes"].to_string().contains("own mean is below zero"));
    let id = b.table(json!([median(), below]), compare("difference"));
    assert_eq!(row(&b.preview(id)), ["-1000", "", "1", "-2000"]);

    let bad = json!({ "columns": [], "conditions": { "by": ["Cells"], "compare": { "column": "Stain", "control": "x" } } });
    assert!(b.refused("tables.create", bad).contains("do not go by Stain"));
    let plain = b.table(json!([median()]), Value::Null);
    b.refused(
        "math.condition",
        json!({ "id": plain, "column": 0, "part": "mean", "values": [] }),
    );
}

#[test]
fn samples_without_the_tables_gates_add_no_rows() {
    let b = bench("ungated");
    let samples = b.call("samples.list", json!({}));
    let samples: Vec<&Value> = samples.as_array().unwrap().iter().map(|row| &row["id"]).collect();
    let live = |stat: &str| json!({ "kind": "statistic", "path": ["Live"], "stat": stat, "parameter": (stat == "median").then_some("FSC-A") });
    let compare = json!({ "by": ["Cells", "Stain"], "compare": { "column": "Stain", "control": "IgG1" } });
    let id = b.table(json!([live("median"), live("count")]), compare.clone());
    // No sample is gated: every row stays, and the reason is said.
    let preview = b.preview(id);
    assert_eq!(cells(&preview).len(), 6);
    assert!(preview["problems"].to_string().contains("has no population Live"));

    // A1 to A3 and A7 are gated, so K562 HER3 and two of HeLa's have no row.
    for at in [0, 1, 2, 6] {
        b.call(
            "gates.add",
            json!({ "sample": samples[at], "name": "Live", "gate": { "type": "range", "x": 0, "range": { "min": 0.0 } } }),
        );
    }
    let preview = b.preview(id);
    let rows: Vec<Vec<&str>> = cells(&preview).iter().map(|row| row[..6].to_vec()).collect();
    assert_eq!(
        rows,
        [
            ["HeLa", "IgG1", "IgG1", "1510", "707", "2"],
            ["HeLa", "HER2", "IgG1", "3010", "", "1"],
            ["K562", "IgG1", "IgG1", "7010", "", "1"],
        ]
    );
    let problems = preview["problems"].to_string();
    assert!(
        problems.contains("4 samples have none of the table's populations, so they are left out. 3 conditions have no row for that reason: "),
        "{problems}"
    );
    assert!(!problems.contains("has no population"), "{problems}");
    let math = json!({ "id": id, "column": 0, "part": "mean", "values": ["HeLa", "HER2"] });
    assert_eq!(
        b.call("math.condition", math)["inputs"].as_array().unwrap().len(),
        1
    );
    let path = b.dir.join("gated.xlsx");
    let report = b.call("tables.export", json!({ "id": id, "path": path }));
    assert_eq!(report["rows"], 3);
    assert_eq!(b.sheet(&path, "Wells").len(), 5);

    // A column over all events has a value for every sample, so all stay.
    let id = b.table(json!([live("median"), median()]), compare);
    assert_eq!(cells(&b.preview(id)).len(), 6);
}

#[test]
fn the_assistant_makes_and_reads_one() {
    let b = bench("tools");
    let tool = |name: &str, arguments: Value| {
        let outcome = call_tool(&b.session, "mcp", name, arguments);
        (outcome.error, outcome.text)
    };
    // The results table needs gates.
    for sample in b.call("samples.list", json!({})).as_array().unwrap() {
        b.call(
            "gates.add",
            json!({ "sample": sample["id"], "name": "Cells", "gate": { "type": "range", "x": 0, "range": { "min": 0.0 } } }),
        );
    }
    let ask = |more: Value| {
        let mut arguments = json!({ "by": ["cells", "Stain"], "name_contains": "Sample" });
        arguments
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        tool("results_table", arguments)
    };
    let (error, text) = ask(json!({ "control_column": "Stain", "control": "Isotype" }));
    assert!(
        error
            && text.contains("No sample has Isotype as its Stain. The values are: HER2, HER3, IgG1, IgG2a."),
        "{text}"
    );
    assert!(ask(json!({ "control": "IgG1" })).0);
    assert!(
        tool(
            "results_table",
            json!({ "by": ["Cell"], "name_contains": "Sample" })
        )
        .1
        .contains("No sample holds a Cell.")
    );
    let (error, text) =
        ask(json!({ "control_column": "Stain", "control": "IgG1", "controls": { "HER3": "IgG2a" } }));
    assert!(!error, "{text}");
    let made: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(made["one_row_per"]["compare"]["controls"]["HER3"], "IgG2a");
    let (error, text) = tool(
        "preview_table",
        json!({ "id": made["table"], "name_contains": "Sample" }),
    );
    assert!(!error, "{text}");
    let page: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(page["conditions"], 6);
    assert_eq!(page["rows"][0].as_array().unwrap()[..3], ["HeLa", "IgG1", "IgG1"]);
}

/// A curve of an overlay: its color, label and sample.
type Curve = (String, String, u64);

/// The plots of a page: title and curves.
fn overlays(report: &Value) -> Vec<(String, Vec<Curve>)> {
    let layout = report["layouts"].as_array().unwrap().last().unwrap();
    let items = layout["items"].as_array().unwrap();
    let mut title = String::new();
    let mut plots = Vec::new();
    for item in items {
        if item["kind"] == "text" {
            title = item["text"].as_str().unwrap().to_owned();
            continue;
        }
        let layers = item["layers"].as_array().unwrap().iter();
        let text = |value: &Value| value.as_str().unwrap().to_owned();
        let layers = layers
            .map(|layer| {
                (
                    text(&layer["color"]),
                    text(&layer["label"]),
                    layer["sample"].as_u64().unwrap(),
                )
            })
            .collect();
        plots.push((std::mem::take(&mut title), layers));
    }
    plots
}

#[test]
fn a_plate_becomes_overlays_by_condition_in_one_step() {
    let b = bench("overlays");
    let samples = b.call("samples.list", json!({}));
    let all: Vec<u64> = samples
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_u64().unwrap())
        .collect();
    let steps = || {
        b.call("history.list", json!({}))["steps"]
            .as_array()
            .map(Vec::len)
    };
    let before = steps();
    let made = b.call(
        "layouts.overlays",
        json!({ "samples": all, "curves": "Stain", "plots": ["Cells"], "control": "igg1", "x_param": "FSC-A" }),
    );
    assert_eq!((&made["plots"], &made["drawn"]), (&json!(2), &json!(8)));
    assert_eq!(made["curves"], json!(["IgG1", "HER2", "IgG2a", "HER3"]));
    assert_eq!(steps().map(|n| n - 1), before);

    let plots = overlays(&made);
    assert_eq!(plots[0].0, "HeLa");
    assert_eq!(plots[1].0, "K562");
    // The control is grey and first. Wells that hold the same share a color
    // and are told apart by their well.
    let labels: Vec<&str> = plots[0].1.iter().map(|layer| layer.1.as_str()).collect();
    assert_eq!(
        labels,
        [
            "IgG1 (A01)",
            "IgG1 (A02)",
            "HER2 (A03)",
            "HER2 (A04)",
            "IgG2a",
            "HER3"
        ]
    );
    assert_eq!(plots[0].1[0].0, "#9a9a9a");
    assert_eq!(plots[0].1[0].0, plots[0].1[1].0);
    // The same value has the same color in the next plot.
    assert_eq!(
        plots[1].1[1],
        (plots[0].1[5].0.clone(), "HER3".to_owned(), all[7])
    );
    let notes = made["notes"].to_string();
    assert!(
        notes.contains("1 sample without a value for Stain or Cells left out"),
        "{notes}"
    );
    assert!(notes.contains("also differ in Dose"), "{notes}");
    assert!(
        notes.contains(
            "8 of the 8 curves are of fewer than 100 events, so the shape says little: HeLa, IgG1 (A01)"
        ),
        "{notes}"
    );

    // The key is at the top, in the curves' colors, and above every plot.
    let layout = made["layouts"].as_array().unwrap().last().unwrap().clone();
    let items = layout["items"].as_array().unwrap();
    let key: Vec<&Value> = items.iter().rev().take(5).collect();
    assert_eq!(key[4]["text"], "Stain:");
    assert_eq!(
        (&key[3]["text"], &key[3]["color"]),
        (&json!("IgG1"), &json!("#9a9a9a"))
    );
    let first = items.iter().find(|item| item["kind"] == "plot").unwrap();
    assert!(first["y"].as_f64() > key[0]["y"].as_f64());
    assert!(matches!(
        dispatch(&b.session, "layouts.render", json!({ "id": layout["id"] })),
        Ok(Reply::Frame(frame)) if frame.header["warnings"] == json!([])
    ));

    // Two columns make a table of plots; doses go by size; a combination
    // that no well holds has no plot.
    let made = b.call(
        "layouts.overlays",
        json!({ "samples": all, "curves": "Stain", "plots": ["Cells", "Dose"], "x_param": "FSC-A", "control": "IgG1" }),
    );
    let titles: Vec<String> = overlays(&made).into_iter().map(|plot| plot.0).collect();
    assert_eq!(titles, ["HeLa, 2", "HeLa, 10", "K562, 10"]);

    // Without a column for the plots there is one, without a title.
    let made = b.call(
        "layouts.overlays",
        json!({ "samples": all, "curves": "Cells", "x_param": "FSC-A" }),
    );
    let plots = overlays(&made);
    assert_eq!((plots.len(), plots[0].0.as_str(), plots[0].1.len()), (1, "", 8));
}

#[test]
fn overlays_say_what_they_cannot_show() {
    let b = bench("overlays-refused");
    let samples = b.call("samples.list", json!({}));
    let all: Vec<u64> = samples
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_u64().unwrap())
        .collect();
    let ask = |more: Value| {
        let mut arguments =
            json!({ "samples": all, "curves": "Stain", "plots": ["Cells"], "x_param": "FSC-A" });
        arguments
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        arguments
    };
    for (more, says) in [
        (json!({ "curves": " " }), "Say which"),
        (json!({ "curves": "cells" }), "named twice"),
        (json!({ "curves": "Donor" }), "value for Donor"),
        (json!({ "control": "IgM" }), "IgM"),
        (json!({ "x_param": "PE-A" }), "PE-A"),
        (json!({ "path": ["Live"] }), "population Live"),
        (json!({ "samples": [] }), "Pick the samples"),
    ] {
        let said = b.refused("layouts.overlays", ask(more));
        assert!(said.contains(says), "{said}");
    }
    assert_eq!(b.call("layouts.list", json!({})), json!([]));

    // A sample without the population is left out and named, and a plot
    // without the control is counted.
    for sample in &all[..7] {
        b.call(
            "gates.add",
            json!({ "sample": sample, "name": "Cells", "gate": { "type": "range", "x": 0, "range": { "min": 0.0 } } }),
        );
    }
    let made = b.call(
        "layouts.overlays",
        ask(json!({ "path": ["Cells"], "control": "HER2" })),
    );
    let notes = made["notes"].to_string();
    assert!(
        notes.contains("1 sample without the population Cells left out: A08"),
        "{notes}"
    );
    assert!(notes.contains("1 of the 2 plots have no HER2"), "{notes}");

    // The assistant names the parameter in any case and the path as text.
    let outcome = call_tool(
        &b.session,
        "mcp",
        "overlay_conditions",
        json!({ "name_contains": "Sample", "x": "fsc-a", "population": "Cells", "curves_by": "Stain", "plots_by": ["Cells"] }),
    );
    assert!(!outcome.error, "{}", outcome.text);
    let reply: Value = serde_json::from_str(&outcome.text).unwrap();
    assert_eq!(
        (&reply["plots"], &reply["samples"]),
        (&json!(2), &json!(7)),
        "{reply}"
    );
}
