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

/// What a made-up well holds: its cells, the share of them that are dead, the
/// amounts of dye on live and on dead ones, and the dye's detector voltage.
#[derive(Clone, Copy)]
struct Well {
    events: usize,
    dead: f64,
    dye: [f64; 2],
    volts: u32,
    /// Its scatter against that of the usual cell.
    size: f64,
    /// Detectors besides the dye's, as a spectral instrument has them.
    more: usize,
}

/// 4,000 cells with these amounts of dye, this share of them dead.
fn cells(dead: f64, dye: [f64; 2]) -> Well {
    Well {
        events: 4_000,
        dead,
        dye,
        volts: 400,
        size: 1.0,
        more: 0,
    }
}

/// Writes a little-endian FCS 3.1 file of a well.
fn write_well(path: &Path, well: &str, seed: u64, holds: Well) {
    let Well {
        events,
        dead: share,
        dye,
        volts,
        size: times,
        more,
    } = holds;
    let named = NAMES
        .iter()
        .zip(LABELS)
        .map(|(name, label)| ((*name).to_owned(), label));
    let named: Vec<(String, &str)> = named
        .chain((0..more).map(|at| (format!("D{at}-A"), "")))
        .collect();
    let mut rng = Rng(seed);
    let mut data = Vec::with_capacity(events * named.len() * 4);
    for _ in 0..events {
        let dead = rng.unit() < share;
        let size = times * (60_000.0 + 6_000.0 * rng.normal());
        let grain = 30_000.0 + 3_500.0 * rng.normal();
        let dye = dye[usize::from(dead)] * grain / 30_000.0 * (0.2 * rng.normal()).exp();
        for value in [size, size * (0.8 + 0.01 * rng.normal()), grain, dye] {
            data.extend_from_slice(&(value as f32).to_le_bytes());
        }
        for _ in 0..more {
            data.extend_from_slice(&100_f32.to_le_bytes());
        }
    }
    let text = |start: usize| {
        let mut text = format!(
            "|$BEGINANALYSIS|0|$ENDANALYSIS|0|$BEGINSTEXT|0|$ENDSTEXT|0|$BEGINDATA|{start:08}|$ENDDATA|{:08}|\
             $BYTEORD|1,2,3,4|$DATATYPE|F|$MODE|L|$NEXTDATA|0|$PAR|{}|$TOT|{events}|$CYT|Test cytometer|\
             $PLATEID|P1|$WELLID|{well}|$P4V|{volts}|",
            start + data.len() - 1,
            named.len(),
        );
        for (at, (name, label)) in named.iter().enumerate() {
            let n = at + 1;
            text.push_str(&format!("$P{n}B|32|$P{n}E|0,0|$P{n}N|{name}|$P{n}R|262144|"));
            if !label.is_empty() {
                text.push_str(&format!("$P{n}S|{label}|"));
            }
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

/// A workspace with these wells, five to a row.
fn workspace(name: &str, wells: &[Well]) -> (Session, PathBuf, Vec<u64>) {
    let dir = std::env::temp_dir().join(format!("flowgo-lines-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let mut paths = Vec::new();
    for (at, holds) in wells.iter().enumerate() {
        let well = format!("{}{:02}", ['A', 'B', 'C', 'D', 'E', 'F', 'G'][at / 5], at % 5 + 1);
        let path = dir.join(format!("{well}.fcs"));
        write_well(&path, &well, at as u64 + 1, *holds);
        paths.push(path);
    }
    let s = Session::new(SessionConfig::under(dir.join("app")));
    call(&s, "workspace.create", json!({ "path": dir.join("w.flowgo") }));
    let added = call(&s, "samples.add", json!({ "paths": paths }));
    let ids = added["added"].as_array().unwrap();
    let ids = ids.iter().map(|id| id.as_u64().unwrap()).collect();
    (s, dir, ids)
}

/// Row A holds a cell line that takes up much dye, row B one that takes up
/// little: its dead cells hold less than the live ones of row A. The last
/// well of row B has too few cells for a line of its own.
fn plate(name: &str) -> (Session, PathBuf, Vec<u64>) {
    let mut wells = [cells(0.4, [3_000.0, 60_000.0]); 10];
    wells[5..].fill(cells(0.4, [40.0, 1_000.0]));
    wells[9].events = 400;
    workspace(name, &wells)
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
    drop(s);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn unmixing_first_is_advised_once_for_several_cell_lines() {
    let advice = |report: &Value| -> usize {
        let notes = report["live_lines"]["notes"].as_array().unwrap();
        let advises = |note: &&Value| note.as_str().unwrap().contains("unmix these samples");
        notes.iter().filter(advises).count()
    };
    let spectral = |name: &str, more: usize| {
        let mut wells = [cells(0.4, [3_000.0, 60_000.0]); 10];
        wells[5..].fill(cells(0.4, [40.0, 1_000.0]));
        for well in &mut wells {
            well.more = more;
        }
        workspace(name, &wells)
    };
    let (s, dir, ids) = spectral("raw", 31);
    // Without a map there may be one cell line only.
    assert_eq!(advice(&gate(&s, &ids, Value::Null)), 0);
    call(&s, "history.undo", json!({}));
    map(&s, "Cell line");
    let report = gate(&s, &ids, Value::Null);
    assert_eq!(advice(&report), 1, "{}", report["live_lines"]["notes"]);
    assert!(
        report["live_lines"]["notes"][0]
            .as_str()
            .unwrap()
            .contains("on V450-A")
    );
    call(&s, "history.undo", json!({}));
    assert_eq!(advice(&gate(&s, &ids[..5], Value::Null)), 0);
    drop(s);
    let _ = fs::remove_dir_all(dir);

    // An instrument with few detectors has nothing to unmix.
    let (s, dir, ids) = spectral("few", 0);
    map(&s, "Cell line");
    assert_eq!(advice(&gate(&s, &ids, Value::Null)), 0);
    drop(s);
    let _ = fs::remove_dir_all(dir);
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
    drop(s);
    let _ = fs::remove_dir_all(dir);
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
    drop(s);
    let _ = fs::remove_dir_all(dir);
}

/// Cells without the dye, and dyed ones.
const DYE: [f64; 2] = [150.0, 3_000.0];

#[test]
fn a_cell_line_nearly_all_dyed_is_said_once() {
    let mut wells = [cells(0.3, DYE); 10];
    wells[5..].fill(cells(0.96, DYE));
    wells[9].dead = 0.995;
    let (s, dir, ids) = workspace("dyed", &wells);
    map(&s, "Cell line");
    let report = gate(&s, &ids, Value::Null);
    let notes = report["live_lines"]["notes"].as_array().unwrap().clone();
    assert_eq!(notes.len(), 1, "{notes:?}");
    let note = notes[0].as_str().unwrap();
    assert!(
        note.starts_with(
            "Nearly all cells of Line B took up the dye and count as dead. The live gate keeps 4%"
        ),
        "{note}"
    );
    // Only the well with next to no live cells is still marked by itself.
    let review = report["review"].as_array().unwrap();
    assert_eq!(review.len(), 1, "{review:?}");
    assert_eq!(review[0]["sample"], ids[9]);
    assert!(
        review[0]["reason"]
            .as_str()
            .unwrap()
            .contains("too few for a median")
    );

    // The note stays with the gates.
    let held = call(&s, "gates.live.notes", json!({}));
    assert_eq!(held, json!([{ "note": note, "samples": ids[5..].to_vec() }]));
    let here = call(&s, "gates.live.notes", json!({ "samples": ids[..5].to_vec() }));
    assert_eq!(here, json!([]));
    let why = call(
        &s,
        "math.gate",
        json!({ "sample": ids[5], "population": live(&s, ids[5]).1 }),
    );
    assert!(
        why["notes"].to_string().contains("Line B took up the dye"),
        "{why}"
    );
    let outcome = call_tool(&s, "mcp", "check_plate", json!({ "samples": ids }));
    let checked: Value = serde_json::from_str(&outcome.text).unwrap();
    assert_eq!(checked["nothing_to_look_at"], false);
    assert_eq!(
        checked["live_gates_of_whole_cell_lines"],
        json!([{ "note": note, "samples": 5 }])
    );
    call(&s, "history.undo", json!({}));
    assert_eq!(call(&s, "gates.live.notes", json!({})), json!([]));
    drop(s);
    let _ = fs::remove_dir_all(dir);
}

/// Whether the reply says that nothing shows if the cells are dyed.
fn unsettled(report: &Value) -> bool {
    report["live_lines"]["notes"][0]
        .as_str()
        .unwrap()
        .contains("nothing tells whether that group took up the dye")
}

#[test]
fn a_line_gated_alone_is_compared_with_the_other_samples() {
    // Row A is all dyed. Row B shows both groups, but is recorded at another
    // voltage in the first workspace.
    let mut wells = [cells(1.0, DYE); 10];
    wells[5..].fill(Well {
        volts: 500,
        ..cells(0.4, DYE)
    });
    let (s, dir, ids) = workspace("alone", &wells);
    let report = gate(&s, &ids[..5], Value::Null);
    assert!(unsettled(&report), "{report}");
    assert_eq!(report["live_lines"]["elsewhere"], Value::Null);
    assert_eq!(report["review"], json!([]));
    assert!(live(&s, ids[0]).0 > 95.0);
    let held = call(&s, "gates.live.notes", json!({}));
    assert_eq!(held[0]["samples"], json!(ids[..5].to_vec()));
    drop(s);
    let _ = fs::remove_dir_all(dir);

    wells[5..].fill(cells(0.4, DYE));
    let (s, dir, ids) = workspace("beside", &wells);
    let report = gate(&s, &ids[..5], Value::Null);
    assert!(!unsettled(&report), "{report}");
    assert_eq!(
        report["live_lines"]["elsewhere"],
        json!({ "samples": 5, "unstained": false })
    );
    let (share, population) = live(&s, ids[0]);
    assert!(share < 5.0, "{share}");
    let why = call(
        &s,
        "math.gate",
        json!({ "sample": ids[0], "population": population }),
    );
    assert!(
        why.to_string()
            .contains("The usual gap of 5 other samples of the workspace"),
        "{why}"
    );
    // The others have no gates for having been looked at.
    let tree = call(&s, "gates.tree", json!({ "sample": ids[5] }));
    assert_eq!(tree["populations"], json!([]));
    drop(s);
    let _ = fs::remove_dir_all(dir);
}

/// A plate of cell lines whose groups run into each other, so that all of
/// them together show no gap: three wells with live and dead cells, then 32
/// of one group each, with a little more dye in each.
fn smeared(name: &str) -> (Session, PathBuf, Vec<u64>) {
    let mut wells = vec![cells(0.7, [300.0, 3_000.0]); 3];
    wells.extend((0..32).map(|well| cells(0.0, [350.0 * 1.075_f64.powi(well), 0.0])));
    workspace(name, &wells)
}

#[test]
fn one_line_that_shows_a_gap_places_the_gates_of_the_others() {
    let (s, dir, ids) = smeared("few");
    call(
        &s,
        "platemap.apply",
        json!({ "text": "Well\tCell line\nA1:A3\tLine A\nA4:B5\tLine B\nC1:C5\tLine C\nD1:D5\tLine D\nE1:E5\tLine E\nF1:G5\tLine F\n" }),
    );
    let report = gate(&s, &ids, Value::Null);
    let notes = report["live_lines"]["notes"].as_array().unwrap();
    let note = notes[0].as_str().unwrap();
    assert!(
        note.starts_with("Of these 35 samples, only the 3 of Line A show live and dead cells clearly apart."),
        "{notes:?}"
    );
    assert!(
        notes[1..]
            .iter()
            .all(|note| note.as_str().unwrap().contains("count as dead")),
        "{notes:?}"
    );
    let own: Vec<&Value> = report["live_lines"]["lines"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|line| line["own"] == true)
        .map(|line| &line["value"])
        .collect();
    assert_eq!(own, ["Line A"]);
    assert_eq!(report["live_lines"]["elsewhere"], Value::Null);
    for &id in &ids[3..8] {
        assert!(live(&s, id).0 > 85.0, "sample {id}: {}% live", live(&s, id).0);
    }
    for &id in &ids[25..] {
        assert!(live(&s, id).0 < 15.0, "sample {id}: {}% live", live(&s, id).0);
    }
    // The record says whose gap it is.
    let population = live(&s, ids[30]).1;
    let why = call(
        &s,
        "math.gate",
        json!({ "sample": ids[30], "population": population }),
    );
    assert!(
        why.to_string()
            .contains("The usual gap of the 3 samples of Line A"),
        "{why}"
    );
    assert!(
        why.to_string()
            .contains("so it is that of the 3 samples of Line A"),
        "{why}"
    );
    drop(s);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_note_does_not_deny_the_samples_that_show_a_gap() {
    // Two wells are too few to go by.
    let mut wells = vec![cells(1.0, DYE); 32];
    wells[..2].fill(cells(0.8, DYE));
    let (s, dir, ids) = workspace("two", &wells);
    let report = gate(&s, &ids, Value::Null);
    assert!(unsettled(&report), "{report}");
    let note = report["live_lines"]["notes"][0].as_str().unwrap();
    assert!(
        note.contains("too few of the samples gated with them show live and dead cells apart"),
        "{note}"
    );
    drop(s);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn unstained_samples_tell_dyed_cells_from_live_ones() {
    // Rows A and B are one group each, dyed and not. Row C has no dye.
    let mut wells = [cells(1.0, DYE); 13];
    wells[5..10].fill(cells(0.0, [250.0, 0.0]));
    wells[10..].fill(cells(0.0, DYE));
    let (s, dir, ids) = workspace("unstained", &wells);
    assert!(unsettled(&gate(&s, &ids[..5], Value::Null)));
    call(&s, "history.undo", json!({}));

    call(
        &s,
        "platemap.apply",
        json!({ "text": "Well\tStain\nC1:C3\tUnstained\n" }),
    );
    let report = gate(&s, &ids[..5], Value::Null);
    assert_eq!(
        report["live_lines"]["elsewhere"],
        json!({ "samples": 3, "unstained": true })
    );
    assert!(live(&s, ids[0]).0 < 5.0);
    // Cells that glow a little more than the unstained ones are kept, and
    // there is nothing left to say of them.
    let report = gate(&s, &ids[5..10], Value::Null);
    assert_eq!(report["live_lines"]["notes"].as_array().unwrap().len(), 1);
    assert!(live(&s, ids[5]).0 > 97.0);
    drop(s);
    let _ = fs::remove_dir_all(dir);
}

/// A plate of large cells in row A and small ones in row B, whose last well
/// has few of them, gated on size against height.
#[test]
fn a_well_with_few_cells_borrows_the_single_cells_of_its_cell_line() {
    let mut wells = [cells(0.0, [40.0, 40.0]); 10];
    wells[5..].iter_mut().for_each(|well| {
        well.size = 0.6;
        well.events = 1_000;
    });
    wells[9].events = 300;
    let (s, dir, ids) = workspace("singles", &wells);
    map(&s, "Cell line");
    let steps = json!([{ "kind": "single_cells", "x": 0, "y": 1 }]);
    let singles = |lines: &str| {
        let report = call(
            &s,
            "gates.auto.plate",
            json!({ "like": ids[0], "samples": ids, "steps": steps, "cell_lines": lines }),
        );
        let gate = |id: u64| call(&s, "gates.tree", json!({ "sample": id }))["populations"][0].clone();
        let why = |id: u64| {
            let population = gate(id)["id"].clone();
            call(&s, "math.gate", json!({ "sample": id, "population": population })).to_string()
        };
        let kept = gate(ids[9])["count"].as_u64().unwrap();
        (report, kept, why(ids[9]), why(ids[5]))
    };
    let (report, kept, why, _) = singles("");
    assert_eq!(report["live_lines"], Value::Null);
    assert!(kept < 100, "{kept}");
    assert!(why.contains("fitted to all 10 samples"), "{why}");
    call(&s, "history.undo", json!({}));

    let (report, kept, why, own) = singles("Cell line");
    assert_eq!(report["live_lines"], Value::Null);
    assert_eq!(report["review"], json!([]));
    assert!(kept > 270, "{kept}");
    assert!(
        why.contains("fitted to all the samples of Line B together"),
        "{why}"
    );
    assert!(
        own.contains("around the cluster that holds most of them"),
        "{own}"
    );
    drop(s);
    fs::remove_dir_all(dir).unwrap();
}
