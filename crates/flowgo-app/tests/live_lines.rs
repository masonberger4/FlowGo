//! The live gate within each cell line of a plate map, on a made-up plate
//! whose two cell lines take up different amounts of the dye.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};

use flowgo_app::assistant::call_tool;
use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use serde_json::{Value, json};

const NAMES: [&str; 4] = ["FSC-A", "FSC-H", "SSC-A", "V450-A"];
const LABELS: [&str; 4] = ["Size", "Height", "Grain", "Live Dead"];

/// Repeatable random numbers.
struct Rng(u64);

impl Rng {
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (((z ^ (z >> 31)) >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }

    fn normal(&mut self) -> f64 {
        (-2.0 * self.unit().ln()).sqrt() * (std::f64::consts::TAU * self.unit()).cos()
    }
}

/// Writes a little-endian FCS 3.1 file of `events` cells, 40% of them dead,
/// with these amounts of dye on live and on dead ones.
fn write_well(path: &Path, well: &str, seed: u64, events: usize, dye: [f64; 2]) {
    let mut rng = Rng(seed);
    let mut data = Vec::with_capacity(events * NAMES.len() * 4);
    for _ in 0..events {
        let dead = rng.unit() < 0.4;
        let size = 60_000.0 + 6_000.0 * rng.normal();
        let grain = 30_000.0 + 3_500.0 * rng.normal();
        let dye = dye[usize::from(dead)] * grain / 30_000.0 * (0.2 * rng.normal()).exp();
        for value in [size, size * (0.8 + 0.01 * rng.normal()), grain, dye] {
            data.extend_from_slice(&(value as f32).to_le_bytes());
        }
    }
    let text = |start: usize| {
        let mut text = format!(
            "|$BEGINANALYSIS|0|$ENDANALYSIS|0|$BEGINSTEXT|0|$ENDSTEXT|0|$BEGINDATA|{start:08}|$ENDDATA|{:08}|\
             $BYTEORD|1,2,3,4|$DATATYPE|F|$MODE|L|$NEXTDATA|0|$PAR|{}|$TOT|{events}|$CYT|Test cytometer|\
             $PLATEID|P1|$WELLID|{well}|",
            start + data.len() - 1,
            NAMES.len(),
        );
        for (at, name) in NAMES.iter().enumerate() {
            let n = at + 1;
            text.push_str(&format!(
                "$P{n}B|32|$P{n}E|0,0|$P{n}N|{name}|$P{n}R|262144|$P{n}S|{}|",
                LABELS[at]
            ));
        }
        text
    };
    let start = 58 + text(0).len();
    let text = text(start);
    let mut bytes = format!(
        "FCS3.1    {:>8}{:>8}{:>8}{:>8}{:>8}{:>8}",
        58,
        58 + text.len() - 1,
        start,
        start + data.len() - 1,
        0,
        0
    )
    .into_bytes();
    bytes.extend_from_slice(text.as_bytes());
    bytes.extend_from_slice(&data);
    fs::write(path, bytes).unwrap();
}

fn call(session: &Session, command: &str, arguments: Value) -> Value {
    match dispatch(session, command, arguments) {
        Ok(Reply::Json(value)) => value,
        other => panic!("{command} gave {other:?}"),
    }
}

/// Row A holds a cell line that takes up much dye, row B one that takes up
/// little: its dead cells hold less than the live ones of row A. The last
/// well of row B has too few cells for a line of its own.
fn plate(name: &str) -> (Session, PathBuf, Vec<u64>) {
    let dir = std::env::temp_dir().join(format!("flowgo-lines-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let mut paths = Vec::new();
    for at in 0..10u64 {
        let (row, dye) = if at < 5 {
            ('A', [3_000.0, 60_000.0])
        } else {
            ('B', [40.0, 1_000.0])
        };
        let well = format!("{row}{:02}", at % 5 + 1);
        let path = dir.join(format!("{well}.fcs"));
        write_well(&path, &well, at + 1, if at == 9 { 400 } else { 4_000 }, dye);
        paths.push(path);
    }
    let s = Session::new(SessionConfig::under(dir.join("app")));
    call(&s, "workspace.create", json!({ "path": dir.join("w.flowgo") }));
    let added = call(&s, "samples.add", json!({ "paths": paths }));
    let ids = added["added"].as_array().unwrap();
    let ids = ids.iter().map(|id| id.as_u64().unwrap()).collect();
    (s, dir, ids)
}

fn gate(s: &Session, ids: &[u64], cell_lines: Value) -> Value {
    let mut arguments = json!({ "like": ids[0], "samples": ids, "steps": [
        { "kind": "cells", "x": 0, "y": 2 },
        { "kind": "live", "x": 3, "y": 2 },
    ] });
    if !cell_lines.is_null() {
        arguments["cell_lines"] = cell_lines;
    }
    call(s, "gates.auto.plate", arguments)
}

/// The percentage of a sample's cells that are live, and its live gate.
fn live(s: &Session, sample: u64) -> (f64, Value) {
    let tree = call(s, "gates.tree", json!({ "sample": sample }))["populations"].clone();
    let count = |at: usize| tree[at]["count"].as_f64().unwrap();
    (100.0 * count(1) / count(0), tree[1]["id"].clone())
}

fn map(s: &Session, heading: &str) {
    call(
        s,
        "platemap.apply",
        json!({ "text": format!("Well\t{heading}\nA1:A5\tLine A\nB1:B5\tLine B\n") }),
    );
}

#[test]
fn each_cell_line_of_the_plate_map_gets_its_own_live_line() {
    let (s, dir, ids) = plate("own");
    let found = call(&s, "gates.auto.lines", json!({ "samples": ids }));
    assert_eq!(found, json!({ "usual": null, "columns": [] }));

    // Without a map one line serves both, and the small well borrows it.
    let before = gate(&s, &ids, Value::Null);
    assert_eq!(before["live_lines"]["column"], Value::Null);
    assert_eq!(before["live_lines"]["asked"], false);
    let one_line = live(&s, ids[9]).0;
    assert!(one_line > 95.0, "{one_line}");
    call(&s, "history.undo", json!({}));

    map(&s, "Cell line");
    let found = call(&s, "gates.auto.lines", json!({ "samples": ids }));
    assert_eq!(found["usual"], "Cell line");
    assert_eq!(
        found["columns"],
        json!([{ "name": "Cell line", "values": 2, "samples": 10 }])
    );
    let report = gate(&s, &ids, Value::Null);
    let lines = &report["live_lines"];
    assert_eq!(lines["column"], "Cell line");
    assert_eq!(lines["unnamed"], 0);
    for (at, value) in ["Line A", "Line B"].iter().enumerate() {
        assert_eq!(lines["lines"][at]["value"], *value);
        assert_eq!(lines["lines"][at]["samples"], 5);
        assert_eq!(lines["lines"][at]["own"], true);
    }
    assert_eq!(report["review"], json!([]));
    for &id in &ids {
        let share = live(&s, id).0;
        assert!((52.0..68.0).contains(&share), "sample {id}: {share}% live");
    }

    // The gate's record names the cell line, also after opening again.
    let why = |id: u64| {
        let population = live(&s, id).1;
        call(&s, "math.gate", json!({ "sample": id, "population": population })).to_string()
    };
    let (own, small) = (why(ids[0]), why(ids[9]));
    assert!(
        own.contains("The usual gap of the samples of Line A") && own.contains("Cell line"),
        "{own}"
    );
    assert!(
        small.contains("fitted to all the samples of Line B together"),
        "{small}"
    );
    call(&s, "workspace.close", json!({}));
    call(&s, "workspace.open", json!({ "path": dir.join("w.flowgo") }));
    assert_eq!(why(ids[0]), own);
    // Windows deletes no file that is still open.
    drop(s);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_column_can_be_chosen_or_left_out() {
    let (s, dir, ids) = plate("chosen");
    map(&s, "Donor");
    let found = call(&s, "gates.auto.lines", json!({ "samples": ids }));
    assert_eq!(found["usual"], Value::Null);

    // A column that is not known for cell lines is only used when named.
    let report = gate(&s, &ids, Value::Null);
    assert_eq!(report["live_lines"]["column"], Value::Null);
    assert_eq!(report["live_lines"]["columns"], json!(["Donor"]));
    call(&s, "history.undo", json!({}));
    let report = gate(&s, &ids, json!("donor"));
    assert_eq!(report["live_lines"]["column"], "Donor");
    assert_eq!(report["live_lines"]["lines"][1]["own"], true);
    call(&s, "history.undo", json!({}));
    let report = gate(&s, &ids, json!(""));
    assert_eq!(report["live_lines"]["asked"], true);
    assert_eq!(report["live_lines"]["lines"], json!([]));
    call(&s, "history.undo", json!({}));

    let error = dispatch(
        &s,
        "gates.auto.plate",
        json!({ "like": ids[0], "samples": ids, "cell_lines": "Clone",
                "steps": [{ "kind": "live", "x": 3, "y": 2 }] }),
    )
    .expect_err("no such column");
    assert!(error.message.contains("It has Donor."), "{}", error.message);
    // Other gates do not ask for it.
    let cells = call(
        &s,
        "gates.auto.plate",
        json!({ "like": ids[0], "samples": ids, "cell_lines": "Clone",
                "steps": [{ "kind": "cells", "x": 0, "y": 2 }] }),
    );
    assert_eq!(cells["live_lines"], Value::Null);
    // Windows deletes no file that is still open.
    drop(s);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_assistant_is_told_to_ask_for_the_cell_lines() {
    let (s, dir, ids) = plate("assistant");
    let tool = |name: &str, arguments: Value| -> Value {
        let outcome = call_tool(&s, "mcp", name, arguments);
        serde_json::from_str(&outcome.text).unwrap_or_else(|_| panic!("{name}: {}", outcome.text))
    };
    tool("workspace_state", json!({}));
    let reply = tool("auto_gate_samples", json!({ "samples": ids }));
    assert!(
        reply["notes"]
            .to_string()
            .contains("Ask the person which wells hold which cell line")
    );
    tool("undo", json!({}));
    map(&s, "Donor");
    let reply = tool("auto_gate_samples", json!({ "samples": ids }));
    assert_eq!(reply["live_lines"]["plate_map_columns"], json!(["Donor"]));
    tool("undo", json!({}));
    let reply = tool(
        "auto_gate_samples",
        json!({ "samples": ids, "cell_line_column": "Donor" }),
    );
    assert_eq!(reply["live_lines"]["by"], "Donor");
    assert_eq!(reply["live_lines"]["lines"][0]["own"], true, "{reply}");
    // Windows deletes no file that is still open.
    drop(s);
    fs::remove_dir_all(dir).unwrap();
}
