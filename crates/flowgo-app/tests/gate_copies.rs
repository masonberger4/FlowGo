//! What copied gates say of where they came from, and which samples are far
//! from their plate, through the interface's commands on a public FCS file.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};

use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use serde_json::{Value, json};

const SAMPLE: &str = "fortessa_fcs3.0_float_be.fcs";

fn call(session: &Session, command: &str, arguments: Value) -> Value {
    match dispatch(session, command, arguments) {
        Ok(Reply::Json(value)) => value,
        other => panic!("{command} gave {other:?}"),
    }
}

/// The public file as another data set of this name: its last value is changed.
fn variant(dir: &Path, name: &str, bit: u8) -> PathBuf {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../flowgo-fcs/tests/data/public")
        .join(SAMPLE);
    let mut bytes = fs::read(fixture).unwrap();
    let end: usize = std::str::from_utf8(&bytes[34..42])
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    bytes[end] ^= bit;
    let path = dir.join(name);
    fs::write(&path, bytes).unwrap();
    path
}

/// A workspace with samples of these names, and their ids.
fn workspace(test: &str, names: &[&str]) -> (Session, PathBuf, Vec<u64>) {
    let dir = std::env::temp_dir().join(format!("flowgo-copies-{test}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let session = Session::new(SessionConfig::under(dir.join("app")));
    call(
        &session,
        "workspace.create",
        json!({ "path": dir.join("w.flowgo") }),
    );
    let paths: Vec<PathBuf> = (1..)
        .zip(names)
        .map(|(bit, name)| variant(&dir, name, bit))
        .collect();
    let added = call(&session, "samples.add", json!({ "paths": paths }));
    let ids = added["added"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_u64().unwrap())
        .collect();
    (session, dir, ids)
}

/// An automatic Cells gate on one sample.
fn auto_cells(s: &Session, sample: u64) {
    let linear: Vec<Value> = call(s, "scales.list", json!({ "sample": sample }))
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["scale"]["type"] == "linear" && row["name"] != "Time")
        .map(|row| row["index"].clone())
        .collect();
    call(
        s,
        "gates.auto.plate",
        json!({ "like": sample, "samples": [sample], "steps": [
            { "kind": "cells", "x": linear[0], "y": linear[1], "tightness": "tight" }
        ] }),
    );
}

/// The only population of a sample.
fn only(s: &Session, sample: u64) -> Value {
    let tree = call(s, "gates.tree", json!({ "sample": sample }));
    let populations = tree["populations"].as_array().unwrap();
    assert_eq!(populations.len(), 1, "{tree}");
    populations[0].clone()
}

fn why(s: &Session, sample: u64) -> Value {
    let population = only(s, sample);
    call(
        s,
        "math.gate",
        json!({ "sample": sample, "population": population["id"] }),
    )
}

fn input<'a>(math: &'a Value, name: &str) -> Option<&'a str> {
    let inputs = math["inputs"].as_array().unwrap();
    inputs
        .iter()
        .find(|input| input["name"] == name)
        .and_then(|input| input["value"].as_str())
}

fn noted(math: &Value, words: &str) -> bool {
    let notes = math["notes"].as_array().unwrap();
    notes.iter().any(|note| note.as_str().unwrap().contains(words))
}

/// Moves the first corner of a sample's only gate by hand.
fn nudge(s: &Session, sample: u64) {
    let population = only(s, sample);
    let mut gate = population["gate"].clone();
    gate["vertices"][0][0] = json!(gate["vertices"][0][0].as_f64().unwrap() * 0.9);
    call(
        s,
        "gates.edit",
        json!({ "sample": sample, "edits": [{ "id": population["id"], "gate": gate }] }),
    );
}

fn copy(s: &Session, from: u64, to: u64) {
    call(s, "gates.copy", json!({ "from": from, "to": [to] }));
}

const CHANGED_HERE: &str = "changed on this sample after it was copied";
const CHANGED_BEFORE: &str = "changed after the rule placed it and before it was copied";

#[test]
fn a_copy_says_whose_gate_it_is_and_which_rule_placed_that_one() {
    let (s, _dir, ids) = workspace("rule", &["one.fcs", "two.fcs", "three.fcs"]);
    auto_cells(&s, ids[0]);
    let first = why(&s, ids[0]);
    copy(&s, ids[0], ids[1]);

    let listed = only(&s, ids[1]);
    assert_eq!((&listed["copied"], listed.get("auto")), (&json!(true), None));
    assert_eq!(only(&s, ids[0]).get("copied"), None);
    let second = why(&s, ids[1]);
    assert_eq!(second["formula"], first["formula"]);
    assert_eq!(input(&second, "Outlines"), Some("Tight"));
    assert_eq!(input(&second, "Copied from"), Some("A01, one"));
    assert_eq!(input(&second, "Placed by the rule on"), Some("A01, one"));
    assert_eq!(second["result"], listed["count"].to_string());
    assert!(
        noted(&second, "fitted to the events of A01, one itself"),
        "{second}"
    );
    assert!(!noted(&second, "this sample itself"), "{second}");
    assert!(!noted(&second, CHANGED_HERE) && !noted(&second, CHANGED_BEFORE));

    // A copy of the copy is still the first sample's gate.
    copy(&s, ids[1], ids[2]);
    assert_eq!(input(&why(&s, ids[2]), "Copied from"), Some("A01, one"));
    call(&s, "history.undo", json!({}));

    // Moved here by hand, it says so, and so does what is copied from it.
    nudge(&s, ids[1]);
    assert!(noted(&why(&s, ids[1]), CHANGED_HERE));
    copy(&s, ids[1], ids[2]);
    let third = why(&s, ids[2]);
    assert_eq!(input(&third, "Copied from"), Some("A01, two"));
    assert_eq!(input(&third, "Placed by the rule on"), Some("A01, one"));
    assert!(
        noted(&third, CHANGED_BEFORE) && !noted(&third, CHANGED_HERE),
        "{third}"
    );
    for _ in 0..2 {
        call(&s, "history.undo", json!({}));
    }
    assert_eq!(why(&s, ids[1]), second);

    // The same when the first one was moved before it was copied.
    nudge(&s, ids[0]);
    copy(&s, ids[0], ids[1]);
    assert!(noted(&why(&s, ids[1]), CHANGED_BEFORE));
}

#[test]
fn a_copy_of_a_gate_drawn_by_hand_says_where_it_was_drawn() {
    let (s, _dir, ids) = workspace("hand", &["one.fcs", "two.fcs"]);
    let gate = json!({ "type": "polygon", "x": 0, "y": 1,
                       "vertices": [[0.0, 0.0], [1e5, 0.0], [1e5, 1e5], [0.0, 1e5]] });
    call(
        &s,
        "gates.add",
        json!({ "sample": ids[0], "name": "Cells", "gate": gate }),
    );
    copy(&s, ids[0], ids[1]);
    let drawn = only(&s, ids[1]);
    let math = call(
        &s,
        "math.gate",
        json!({ "sample": ids[1], "population": drawn["id"] }),
    );
    assert_eq!(input(&math, "Copied from"), Some("A01, one"));
    assert_eq!(input(&math, "Placed by the rule on"), None);
    assert!(noted(&math, "no record of a rule"), "{math}");
    assert_eq!(math["result"], drawn["count"].to_string());
}

#[test]
fn a_groups_gates_say_how_they_came_also_by_way_of_a_template() {
    let (s, dir, ids) = workspace("group", &["plate one.fcs", "plate two.fcs"]);
    let group = call(
        &s,
        "groups.create",
        json!({ "name": "Tubes", "live": true,
                "criteria": [{ "keyword": "name", "test": "contains", "value": "plate" }] }),
    )["ids"][0]
        .clone();
    auto_cells(&s, ids[0]);
    call(&s, "groups.apply", json!({ "group": group, "from": ids[0] }));
    let applied = why(&s, ids[1]);
    assert!(noted(&applied, "applied to the group Tubes"), "{applied}");
    assert_eq!(input(&applied, "Copied from"), Some("A01, plate one"));

    // A sample that joins later has them from the group.
    let later = call(
        &s,
        "samples.add",
        json!({ "paths": [variant(&dir, "plate three.fcs", 4)] }),
    )["added"][0]
        .as_u64()
        .unwrap();
    let joined = why(&s, later);
    assert!(
        noted(
            &joined,
            "when it was added to the workspace. The group has it from A01, plate one."
        ),
        "{joined}"
    );

    // Synchronized, a gate moved on one sample is a copy of that one on the
    // others, and on the first it is still the copy that was moved.
    call(
        &s,
        "groups.update",
        json!({ "group": group, "synchronized": true }),
    );
    nudge(&s, ids[1]);
    let synced = why(&s, ids[0]);
    assert!(noted(&synced, "this one was set from A01, plate two"), "{synced}");
    assert!(noted(&synced, CHANGED_BEFORE) && !noted(&synced, CHANGED_HERE));
    assert!(noted(&why(&s, ids[1]), CHANGED_HERE));
    call(&s, "history.undo", json!({}));
    assert!(noted(&why(&s, later), "The group has it from A01, plate one."));

    // A template keeps the rule and leaves the names of samples behind.
    let template = dir.join("Panel.flowgot");
    call(&s, "templates.save", json!({ "path": template }));
    let bytes = fs::read(&template).unwrap();
    assert!(!bytes.windows(9).any(|part| part == b"plate one"));
    let fresh = dir.join("fresh.flowgo");
    call(
        &s,
        "templates.create",
        json!({ "template": template, "path": fresh }),
    );
    let added = call(
        &s,
        "samples.add",
        json!({ "paths": [variant(&dir, "plate four.fcs", 5)] }),
    )["added"][0]
        .as_u64()
        .unwrap();
    assert!(!ids.contains(&added), "the ids of a rule's record are taken");
    let from_template = why(&s, added);
    assert!(
        noted(&from_template, "with the template Panel"),
        "{from_template}"
    );
    assert_eq!(from_template["formula"], applied["formula"]);
    assert_eq!(input(&from_template, "Copied from"), None);
    assert!(noted(
        &from_template,
        "events of the sample it was placed on itself"
    ));
}

#[test]
fn a_sample_far_from_its_plate_says_why() {
    let names = ["a.fcs", "b.fcs", "c.fcs", "d.fcs", "e.fcs"];
    let (s, _dir, ids) = workspace("far", &names);
    // Four samples keep most events and the last one few.
    for (at, id) in ids.iter().enumerate() {
        let top = if at == 4 { 5e3 } else { 2.5e5 };
        call(
            &s,
            "gates.add",
            json!({ "sample": id, "name": "Cells",
                    "gate": { "type": "polygon", "x": 0, "y": 1,
                              "vertices": [[0.0, 0.0], [top, 0.0], [top, top], [0.0, top]] } }),
        );
    }
    let shares: Vec<Value> = ids
        .iter()
        .map(|id| json!([id, only(&s, *id)["of_parent"]]))
        .collect();
    let far = call(&s, "plate.far", json!({ "shares": shares }));
    assert_eq!(far.as_array().unwrap().len(), 1, "{far} {shares:?}");
    assert_eq!(far[0]["sample"], ids[4]);
    // Too few to say, a share without a value, and a sample that is gone.
    let few = json!([
        shares[0],
        shares[1],
        shares[2],
        shares[4],
        [ids[3], null],
        [9999, 1.0]
    ]);
    assert_eq!(call(&s, "plate.far", json!({ "shares": few })), json!([]));

    let math = |id: u64| call(&s, "math.far", json!({ "sample": id, "path": ["Cells"] }));
    let odd = math(ids[4]);
    assert_eq!(odd["result"], "marked as far from the plate");
    assert_eq!(input(&odd, "Samples compared"), Some("5"));
    let steps = odd["steps"].as_array().unwrap();
    assert_eq!(steps[0]["result"], far[0]["usual"].to_string());
    assert_eq!(
        steps[3]["result"].as_str().unwrap().parse::<f64>().unwrap(),
        far[0]["limit"].as_f64().unwrap()
    );
    assert_eq!(odd["tables"][0]["rows"].as_array().unwrap().len(), 5);
    assert_eq!(math(ids[0])["result"], "not marked");

    // Without the population there is nothing to compare.
    let gate = only(&s, ids[4]);
    call(
        &s,
        "gates.remove",
        json!({ "sample": ids[4], "ids": [gate["id"]] }),
    );
    let none = math(ids[4]);
    assert_eq!(none["result"], Value::Null);
    assert!(noted(&none, "Fewer than 5 samples"), "{none}");
}
