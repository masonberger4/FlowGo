//! The automatic gates worth a look, in the order of what they change, on a
//! made-up plate.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};

use flowgo_app::assistant::call_tool;
use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use serde_json::{Value, json};

const NAMES: [&str; 5] = ["FSC-A", "FSC-H", "SSC-A", "B575-A", "V450-A"];
const LABELS: [&str; 5] = ["Size", "Height", "Grain", "PE", "Live Dead"];
const EVENTS: usize = 4_000;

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

/// One well: how many of the events are debris and how many of the cells
/// are dead, and how bright PE is on live and on dead cells and on debris.
struct Well {
    debris: f64,
    dead: f64,
    pe: [f64; 3],
}

fn events(seed: u64, well: &Well) -> Vec<Vec<f32>> {
    let mut rng = Rng(seed);
    let mut columns = vec![Vec::with_capacity(EVENTS); NAMES.len()];
    for _ in 0..EVENTS {
        let debris = rng.unit() < well.debris;
        let dead = !debris && rng.unit() < well.dead;
        let (size, grain, pe) = if debris {
            (
                9_000.0 + 2_000.0 * rng.normal(),
                6_000.0 + 1_500.0 * rng.normal(),
                well.pe[2],
            )
        } else {
            (
                60_000.0 + 6_000.0 * rng.normal(),
                30_000.0 + 3_500.0 * rng.normal(),
                well.pe[usize::from(dead)],
            )
        };
        let dye = if dead { 40_000.0 } else { 300.0 } * (grain / 30_000.0);
        columns[0].push(size as f32);
        columns[1].push((size * (0.8 + 0.01 * rng.normal())) as f32);
        columns[2].push(grain as f32);
        columns[3].push((pe * (0.3 * rng.normal()).exp()) as f32);
        columns[4].push((dye * (0.25 * rng.normal()).exp()) as f32);
    }
    columns
}

/// Writes a little-endian FCS 3.1 file of 32-bit floats for one well.
fn write_fcs(path: &Path, plate: &str, well: &str, columns: &[Vec<f32>]) {
    let events = columns[0].len();
    let data_len = events * columns.len() * 4;
    let text = |start: usize| {
        let mut text = format!(
            "|$BEGINANALYSIS|0|$ENDANALYSIS|0|$BEGINSTEXT|0|$ENDSTEXT|0|$BEGINDATA|{start:08}|$ENDDATA|{:08}|\
             $BYTEORD|1,2,3,4|$DATATYPE|F|$MODE|L|$NEXTDATA|0|$PAR|{}|$TOT|{events}|$CYT|Test cytometer|\
             $PLATEID|{plate}|$WELLID|{well}|",
            start + data_len - 1,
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
        start + data_len - 1,
        0,
        0
    )
    .into_bytes();
    bytes.extend_from_slice(text.as_bytes());
    for event in 0..events {
        for column in columns {
            bytes.extend_from_slice(&column[event].to_le_bytes());
        }
    }
    fs::write(path, bytes).unwrap();
}

fn call(session: &Session, command: &str, arguments: Value) -> Value {
    match dispatch(session, command, arguments) {
        Ok(Reply::Json(value)) => value,
        other => panic!("{command} gave {other:?}"),
    }
}

fn median(s: &Session, sample: u64, population: &Value) -> f64 {
    call(
        s,
        "stats.compute",
        json!({ "sample": sample, "requests": [
            { "population": population, "stat": "median", "parameter": 3 }] }),
    )["values"][0]
        .as_f64()
        .unwrap()
}

/// Ten wells, all gated: A01 to A07 are alike. In A08 and A09 most cells are
/// dead, and only in A09 the dead ones have another PE. A10 is mostly
/// debris, with a PE of its own.
fn plate() -> (Session, PathBuf, Vec<u64>) {
    let dir = std::env::temp_dir().join(format!("flowgo-doubtful-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let mut paths = Vec::new();
    for at in 0..10u64 {
        let (debris, dead, pe) = match at {
            7 => (0.05, 0.75, [2_000.0, 2_100.0, 200.0]),
            8 => (0.05, 0.75, [2_000.0, 30_000.0, 200.0]),
            9 => (0.6, 0.1, [2_000.0, 2_000.0, 12_000.0]),
            _ => (0.05, 0.1, [2_000.0, 2_000.0, 200.0]),
        };
        let well = format!("A{:02}", at + 1);
        let path = dir.join(format!("{well}.fcs"));
        write_fcs(&path, "P1", &well, &events(at + 1, &Well { debris, dead, pe }));
        paths.push(path);
    }
    let s = Session::new(SessionConfig::under(dir.join("app")));
    call(&s, "workspace.create", json!({ "path": dir.join("w.flowgo") }));
    let added = call(&s, "samples.add", json!({ "paths": paths }));
    let ids: Vec<u64> = added["added"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_u64().unwrap())
        .collect();
    call(
        &s,
        "gates.auto.plate",
        json!({ "like": ids[0], "samples": ids, "steps": [
            { "kind": "cells", "x": 0, "y": 2 },
            { "kind": "single_cells", "x": 0, "y": 1 },
            { "kind": "live", "x": 4, "y": 2 },
        ] }),
    );
    (s, dir, ids)
}

#[test]
fn doubtful_gates_come_in_the_order_of_what_they_change() {
    let (s, dir, ids) = plate();
    let marks = call(&s, "gates.doubtful", json!({}));
    let marked: Vec<(u64, &str)> = marks
        .as_array()
        .unwrap()
        .iter()
        .map(|gate| (gate["sample"].as_u64().unwrap(), gate["gate"].as_str().unwrap()))
        .collect();
    assert_eq!(
        marked,
        [(ids[7], "Live"), (ids[8], "Live"), (ids[9], "Cells")],
        "{marks}"
    );
    assert!(marks[0]["effect"].is_null());

    let found = call(&s, "gates.doubtful", json!({ "effects": true }));
    let order: Vec<u64> = (0..3).map(|at| found[at]["sample"].as_u64().unwrap()).collect();
    assert_eq!(order, [ids[8], ids[7], ids[9]], "{found}");
    let tree = |sample: u64| call(&s, "gates.tree", json!({ "sample": sample }))["populations"].clone();

    // Without the live gate the result is that of the single cells.
    let (live, gates) = (&found[0]["effect"], tree(ids[8]));
    assert_eq!(live["stain"], "PE");
    assert_eq!(live["inside"], "Live");
    assert_eq!(live["events"], gates[2]["count"]);
    assert_eq!(live["with"], median(&s, ids[8], &gates[2]["id"]));
    assert_eq!(live["without"], median(&s, ids[8], &gates[1]["id"]));

    // Without the cells gate the two gates below it stay and take out nearly
    // all of the debris, so it changes little. The same gates placed on all
    // events by hand give the same median.
    let (cells, gates) = (&found[2]["effect"], tree(ids[9]));
    assert_eq!(cells["inside"], "Live");
    assert_eq!(cells["with"], median(&s, ids[9], &gates[2]["id"]));
    let mut parent = Value::Null;
    for gate in [&gates[1], &gates[2]] {
        parent = call(
            &s,
            "gates.add",
            json!({ "sample": ids[9], "parent": parent, "name": "By hand", "gate": gate["gate"] }),
        )["ids"][0]
            .clone();
    }
    assert_eq!(cells["without"], median(&s, ids[9], &parent));
    assert_ne!(cells["without"], cells["with"]);

    // The math of the gate says the same.
    let why = call(
        &s,
        "math.gate",
        json!({ "sample": ids[8], "population": found[0]["population"] }),
    );
    let value = |name: &str| {
        let inputs = why["inputs"].as_array().unwrap();
        let found = inputs.iter().find(|input| input["name"] == name);
        found.unwrap_or_else(|| panic!("no {name} in {why}"))["value"]
            .as_str()
            .unwrap()
            .replace(',', "")
            .parse::<f64>()
            .unwrap()
    };
    let near = |a: f64, b: &Value| (a / b.as_f64().unwrap() - 1.0).abs() < 1e-3;
    assert!(near(value("Median of PE in Live with this gate"), &live["with"]));
    assert!(near(
        value("Median of PE in Live without this gate"),
        &live["without"]
    ));

    // The assistant gets them in the same order.
    let checked = call_tool(&s, "mcp", "check_plate", json!({ "plate": "P1" }));
    let checked: Value = serde_json::from_str(&checked.text).unwrap();
    let first = checked["gates_to_look_at"]["open_first"].as_array().unwrap();
    let samples: Vec<u64> = first.iter().map(|g| g["sample"].as_u64().unwrap()).collect();
    assert_eq!(samples, order);
    let changes = first[0]["changes"].as_str().unwrap();
    assert!(changes.starts_with("Median of PE in Live: "), "{changes}");

    // A gate that was moved is no longer in doubt, and an undo has it again.
    let mut gate = tree(ids[8])[2]["gate"].clone();
    for corner in gate["vertices"].as_array_mut().unwrap() {
        corner[1] = json!(corner[1].as_f64().unwrap() + 10.0);
    }
    call(
        &s,
        "gates.edit",
        json!({ "sample": ids[8], "edits": [{ "id": found[0]["population"], "gate": gate }] }),
    );
    let left = call(&s, "gates.doubtful", json!({ "effects": true }));
    assert_eq!(left.as_array().unwrap().len(), 2);
    call(&s, "history.undo", json!({}));

    // A file that is gone keeps its mark, last.
    fs::remove_file(dir.join("A09.fcs")).unwrap();
    let left = call(&s, "gates.doubtful", json!({ "effects": true }));
    assert_eq!(left[2]["sample"], ids[8]);
    assert!(left[2]["effect"].is_null());
    let _ = fs::remove_dir_all(dir);
}
