//! Automatic gates through the interface's commands, on a public FCS file.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use flowgo_fcs::FcsFile;
use serde_json::{Value, json};

const SAMPLE: &str = "fortessa_fcs3.0_float_be.fcs";

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../flowgo-fcs/tests/data/public")
        .join(name)
}

fn call(session: &Session, command: &str, arguments: Value) -> Value {
    match dispatch(session, command, arguments) {
        Ok(Reply::Json(value)) => value,
        other => panic!("{command} gave {other:?}"),
    }
}

/// A workspace with the sample in it, and the sample's id.
fn workspace(name: &str) -> (Session, PathBuf, u64) {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "flowgo-auto-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let session = Session::new(SessionConfig::under(dir.join("app")));
    call(
        &session,
        "workspace.create",
        json!({ "path": dir.join("w.flowgo") }),
    );
    let report = call(&session, "samples.add", json!({ "paths": [fixture(SAMPLE)] }));
    let id = report["added"][0].as_u64().unwrap();
    (session, dir, id)
}

/// The positions of the sample's parameters shown on a scale of this kind.
fn shown(session: &Session, sample: u64, kind: &str) -> Vec<usize> {
    call(session, "scales.list", json!({ "sample": sample }))
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["scale"]["type"] == kind && row["name"] != "Time")
        .map(|row| row["index"].as_u64().unwrap() as usize)
        .collect()
}

fn median(index: usize) -> f64 {
    let mut column = FcsFile::open(fixture(SAMPLE))
        .unwrap()
        .read_column(index)
        .unwrap();
    column.sort_by(f64::total_cmp);
    column[column.len() / 2]
}

fn populations(session: &Session, sample: u64) -> Vec<Value> {
    call(session, "gates.tree", json!({ "sample": sample }))["populations"]
        .as_array()
        .unwrap()
        .clone()
}

#[test]
fn the_outline_under_a_point_is_shown_and_then_kept() {
    let (s, _dir, id) = workspace("preview");
    let linear = shown(&s, id, "linear");
    let (x, y) = (linear[0], linear[1]);
    let point = [median(x), median(y)];

    // Just off the middle of the events there is a cluster to outline.
    let near = [point[0] * 1.15, point[1] * 1.15];
    let preview = call(
        &s,
        "gates.auto.preview",
        json!({ "sample": id, "x": x, "y": y, "point": near }),
    );
    assert_eq!(preview["gate"]["type"], "polygon");
    assert_eq!(preview["gate"]["x"], x);
    assert_eq!(preview["gate"]["y"], y);
    let inside = preview["inside"].as_u64().unwrap();
    assert!(inside > 0 && inside < preview["of"].as_u64().unwrap());

    // Nothing is stored by looking.
    assert!(populations(&s, id).is_empty());
    let undo = call(&s, "workspace.state", json!({}))["undo"].clone();
    assert!(undo.as_str().unwrap().starts_with("Add sample"), "{undo}");

    // The outline is an ordinary gate once added, and counts what it said.
    let added = call(
        &s,
        "gates.add",
        json!({ "sample": id, "name": "Picked", "gate": preview["gate"] }),
    );
    let listed = populations(&s, id);
    assert_eq!(listed[0]["id"], added["ids"][0]);
    assert_eq!(listed[0]["count"], inside);

    // Inside that population the tool works too.
    let nested = call(
        &s,
        "gates.auto.preview",
        json!({ "sample": id, "parent": added["ids"][0], "x": x, "y": y, "point": point }),
    );
    assert_eq!(nested["of"], inside);
    assert!(nested["inside"].as_u64().unwrap() <= inside);
}

#[test]
fn a_plate_is_gated_as_one_step_of_undo() {
    let (s, _dir, id) = workspace("plate");
    let linear = shown(&s, id, "linear");
    let biex = shown(&s, id, "biex");
    let steps = json!([
        { "kind": "cells", "x": linear[0], "y": linear[1] },
        { "kind": "live", "name": " Dim ", "x": biex[0], "y": linear[0] },
    ]);
    let arguments = json!({ "like": id, "samples": [id, id], "steps": steps });

    let report = call(&s, "gates.auto.plate", arguments.clone());
    assert_eq!(report["done"], true);
    assert_eq!(report["label"], "Auto gate 1 sample");
    assert_eq!(report["gated"], 1);
    assert_eq!(report["skipped"], json!([]));
    // A sample alone has no plate to differ from.
    assert!(
        report["review"]
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| entry["gate"] != "Cells"),
        "{}",
        report["review"]
    );
    assert_eq!(report["ids"].as_array().unwrap().len(), 2);

    // The second gate is inside the first, and both count events.
    let listed = populations(&s, id);
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0]["name"], "Cells");
    assert_eq!(listed[0]["parent"], Value::Null);
    assert_eq!(listed[1]["name"], "Dim");
    assert_eq!(listed[1]["parent"], listed[0]["id"]);
    let (cells, dim) = (
        listed[0]["count"].as_u64().unwrap(),
        listed[1]["count"].as_u64().unwrap(),
    );
    assert!(cells > 0 && dim > 0 && dim <= cells);
    // The axes the gates count on are stored with them.
    let stored = call(&s, "scales.list", json!({ "sample": id }))
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["stored"] == true)
        .count();
    assert_eq!(stored, 3);

    // A sample that has the first gate already is left alone and named.
    let again = call(&s, "gates.auto.plate", arguments.clone());
    assert_eq!(again["done"], false);
    assert_eq!(again["gated"], 0);
    assert_eq!(again["skipped"][0]["sample"], id);
    assert!(
        again["skipped"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("already has")
    );
    assert_eq!(populations(&s, id).len(), 2);

    // One undo takes the whole plate's gates away, and redo brings them back.
    call(&s, "history.undo", json!({}));
    assert!(populations(&s, id).is_empty());
    call(&s, "history.redo", json!({}));
    assert_eq!(populations(&s, id).len(), 2);

    // Every tightness is taken. These events have no sparse edge, so the
    // outline is much the same.
    let cells = |tightness: &str| {
        call(&s, "history.undo", json!({}));
        let step = json!({ "kind": "cells", "x": linear[0], "y": linear[1], "tightness": tightness });
        call(
            &s,
            "gates.auto.plate",
            json!({ "like": id, "samples": [id], "steps": [step] }),
        );
        populations(&s, id)[0]["count"].as_u64().unwrap()
    };
    let (loose, usual, tight) = (cells("loose"), cells("usual"), cells("tight"));
    assert!(
        loose >= usual && usual >= tight && tight > 0,
        "{loose} {usual} {tight}"
    );

    // Nothing to place, or the same parameter twice, is refused, and so is
    // a live gate asked to be tighter.
    for bad in [
        json!({ "like": id, "samples": [id], "steps": [] }),
        json!({ "like": id, "samples": [id], "steps": [{ "kind": "cells", "x": linear[0], "y": linear[0] }] }),
        json!({ "like": id, "samples": [id], "steps": [
            { "kind": "live", "x": biex[0], "y": linear[0], "tightness": "tight" }] }),
    ] {
        let error = dispatch(&s, "gates.auto.plate", bad).expect_err("refused");
        assert_eq!(error.code, "invalid");
    }
}

/// The inputs of a math reply, by name.
fn input<'a>(math: &'a Value, name: &str) -> &'a str {
    math["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|input| input["name"].as_str().unwrap().starts_with(name))
        .unwrap_or_else(|| panic!("no input {name} in {math}"))["value"]
        .as_str()
        .unwrap()
}

fn noted(math: &Value, words: &str) -> bool {
    math["notes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|note| note.as_str().unwrap().contains(words))
}

#[test]
fn an_automatic_gate_keeps_the_rule_that_made_it() {
    let (s, dir, id) = workspace("record");
    let linear = shown(&s, id, "linear");
    let biex = shown(&s, id, "biex");
    call(
        &s,
        "gates.auto.plate",
        json!({ "like": id, "samples": [id], "steps": [
            { "kind": "cells", "x": linear[0], "y": linear[1], "tightness": "tight" },
            { "kind": "live", "x": biex[0], "y": linear[0] },
        ] }),
    );
    let why = |s: &Session, population: &Value| {
        call(
            s,
            "math.gate",
            json!({ "sample": id, "population": population["id"] }),
        )
    };

    // Both are known as automatic, and the record says how each was made.
    let listed = populations(&s, id);
    assert!(listed.iter().all(|population| population["auto"] == true));
    let cells = why(&s, &listed[0]);
    assert_eq!(cells["title"], "Why Cells is where it is");
    assert_eq!(input(&cells, "Outlines"), "Tight");
    assert_eq!(input(&cells, "Density on the outline"), "15%");
    assert_eq!(input(&cells, "Samples gated together"), "1");
    assert_eq!(cells["result"], listed[0]["count"].to_string());
    assert_eq!(
        input(&cells, "Events it kept when"),
        listed[0]["count"].to_string()
    );
    assert!(!noted(&cells, "was changed after"), "{cells}");
    assert!(!noted(&cells, "has not moved"), "{cells}");

    // The line of the live gate is the one the formula names.
    let live = why(&s, &listed[1]);
    let ratio: f64 = input(&live, "The line").parse().unwrap();
    assert!(ratio > 0.0);
    let formula = live["formula"].as_str().unwrap();
    let named = formula.split(['≤', '×']).nth(1).unwrap().trim();
    let named: f64 = named.parse().unwrap();
    assert!((named / ratio - 1.0).abs() < 1e-3, "{live}");

    // Single cells say from where on an event was taken for a doublet.
    let at = |name: &str| {
        call(&s, "scales.list", json!({ "sample": id }))
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == name)
            .unwrap_or_else(|| panic!("no {name}"))["index"]
            .clone()
    };
    call(&s, "history.undo", json!({}));
    call(
        &s,
        "gates.auto.plate",
        json!({ "like": id, "samples": [id], "steps": [{ "kind": "single_cells", "x": at("FSC-A"), "y": at("FSC-H") }] }),
    );
    let single = why(&s, &populations(&s, id)[0]);
    assert!(
        input(&single, "Doublets: and FSC-A ÷ FSC-H")
            .parse::<f64>()
            .unwrap()
            > 0.0
    );
    assert!(noted(&single, "pass the laser together"), "{single}");
    call(&s, "history.undo", json!({}));
    call(
        &s,
        "gates.auto.plate",
        json!({ "like": id, "samples": [id], "steps": [
            { "kind": "cells", "x": linear[0], "y": linear[1], "tightness": "tight" },
            { "kind": "live", "x": biex[0], "y": linear[0] },
        ] }),
    );
    let listed = populations(&s, id);
    let cells = why(&s, &listed[0]);

    // It is still there when the workspace is opened again.
    call(&s, "workspace.close", json!({}));
    call(&s, "workspace.open", json!({ "path": dir.join("w.flowgo") }));
    assert_eq!(why(&s, &listed[0]), cells);

    // A gate moved by hand says so and keeps the rule. The gate inside it
    // has not moved, and says that something else did.
    let mut gate = listed[0]["gate"].clone();
    let corner = gate["vertices"][0][0].as_f64().unwrap();
    gate["vertices"][0][0] = json!(corner * 0.5);
    for vertex in gate["vertices"].as_array_mut().unwrap() {
        vertex[1] = json!(vertex[1].as_f64().unwrap() * 0.8);
    }
    call(
        &s,
        "gates.edit",
        json!({ "sample": id, "edits": [{ "id": listed[0]["id"], "gate": gate }] }),
    );
    let moved = why(&s, &listed[0]);
    assert!(noted(&moved, "was changed after"), "{moved}");
    assert_eq!(input(&moved, "Outlines"), "Tight");
    let inside = why(&s, &listed[1]);
    assert!(noted(&inside, "has not moved"), "{inside}");
    call(&s, "history.undo", json!({}));
    assert_eq!(why(&s, &listed[0]), cells);

    // Undo takes the record away with the gate, and redo brings both back.
    call(&s, "history.undo", json!({}));
    call(&s, "history.redo", json!({}));
    assert_eq!(why(&s, &listed[0]), cells);
}

#[test]
fn a_gate_drawn_with_the_tool_keeps_its_point_and_one_drawn_by_hand_has_no_record() {
    let (s, _dir, id) = workspace("point");
    let linear = shown(&s, id, "linear");
    let (x, y) = (linear[0], linear[1]);
    let point = [median(x) * 1.15, median(y) * 1.15];
    let preview = call(
        &s,
        "gates.auto.preview",
        json!({ "sample": id, "x": x, "y": y, "point": point }),
    );
    let add = |name: &str, auto: Value| {
        call(
            &s,
            "gates.add",
            json!({ "sample": id, "name": name, "gate": preview["gate"], "auto": auto }),
        )["ids"][0]
            .clone()
    };
    let (picked, hand) = (add("Picked", json!(point)), add("Hand", Value::Null));
    let listed = populations(&s, id);
    assert_eq!(listed[0]["auto"], true);
    assert_eq!(listed[1].get("auto"), None);

    let math = call(&s, "math.gate", json!({ "sample": id, "population": picked }));
    assert!(math["formula"].as_str().unwrap().contains("clicked"));
    assert_eq!(math["result"], listed[0]["count"].to_string());
    let error =
        dispatch(&s, "math.gate", json!({ "sample": id, "population": hand })).expect_err("no record");
    assert_eq!(error.code, "not_found");
}
