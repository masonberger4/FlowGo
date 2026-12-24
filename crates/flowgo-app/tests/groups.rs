//! Sample groups through the interface's commands, on the public FCS files.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use serde_json::{Value, json};

const SAMPLE: &str = "fortessa_fcs3.0_float_be.fcs";

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../flowgo-fcs/tests/data/public")
        .join(SAMPLE)
}

fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "flowgo-groups-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn call(session: &Session, command: &str, arguments: Value) -> Value {
    match dispatch(session, command, arguments) {
        Ok(Reply::Json(value)) => value,
        other => panic!("{command} gave {other:?}"),
    }
}

fn code(session: &Session, command: &str, arguments: Value) -> &'static str {
    match dispatch(session, command, arguments) {
        Err(error) => {
            assert!(error.message.ends_with('.'), "not a sentence: {}", error.message);
            error.code
        }
        Ok(reply) => panic!("{command} should fail, gave {reply:?}"),
    }
}

/// The public file again as another data set: one bit of its last value is
/// flipped.
fn variant(dir: &Path, name: &str, bit: u8) -> PathBuf {
    let mut bytes = fs::read(fixture()).unwrap();
    let data_end: usize = std::str::from_utf8(&bytes[34..42])
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    bytes[data_end] ^= bit;
    let path = dir.join(name);
    fs::write(&path, bytes).unwrap();
    path
}

fn ids(value: &Value) -> Vec<u64> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect()
}

fn group(session: &Session, id: u64) -> Value {
    call(session, "groups.list", json!({}))
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == id)
        .cloned()
        .unwrap_or_else(|| panic!("no group {id}"))
}

fn gates(session: &Session, sample: u64) -> usize {
    call(session, "gates.tree", json!({ "sample": sample }))["populations"]
        .as_array()
        .unwrap()
        .len()
}

#[test]
fn a_live_group_takes_samples_and_gives_them_its_gates() {
    let dir = scratch("live");
    let s = Session::new(SessionConfig::under(dir.join("app")));
    let path = dir.join("w.flowgo");
    call(&s, "workspace.create", json!({ "path": path }));
    let added = call(
        &s,
        "samples.add",
        json!({ "paths": [fixture(), variant(&dir, "copy one.fcs", 1)] }),
    );
    let (first, second) = (
        added["added"][0].as_u64().unwrap(),
        added["added"][1].as_u64().unwrap(),
    );

    let made = call(
        &s,
        "groups.create",
        json!({ "name": " Copies ", "colour": "#3366CC",
                "criteria": [{ "keyword": "name", "test": "contains", "value": "COPY" }] }),
    );
    assert_eq!(made["label"], "Create group Copies");
    let copies = made["ids"][0].as_u64().unwrap();
    let row = group(&s, copies);
    assert_eq!(row["name"], "Copies");
    assert_eq!(row["colour"], "#3366cc");
    assert_eq!(row["live"], true);
    assert_eq!(ids(&row["members"]), vec![second]);
    assert_eq!(row["gates"], 0);

    assert_eq!(code(&s, "groups.create", json!({ "name": "copies" })), "invalid");
    assert_eq!(
        code(&s, "groups.create", json!({ "name": "All Samples" })),
        "invalid"
    );
    assert_eq!(code(&s, "groups.create", json!({ "name": "  " })), "invalid");
    assert_eq!(
        code(&s, "groups.remove", json!({ "group": 999_999 })),
        "not_found"
    );

    // The first sample's gate becomes the group's and its member's.
    call(
        &s,
        "gates.add",
        json!({ "sample": first, "name": "Cells",
                "gate": { "type": "polygon", "x": 0, "y": 1,
                          "vertices": [[0.0, 0.0], [1e5, 0.0], [1e5, 1e5], [0.0, 1e5]] } }),
    );
    let applied = call(&s, "groups.apply", json!({ "group": copies, "from": first }));
    assert_eq!(applied["label"], "Apply gates to group Copies");
    assert_eq!(gates(&s, second), 1);
    assert_eq!(group(&s, copies)["gates"], 1);

    // A sample added later fits the rule, so it joins with the gate, and
    // one undo takes back both.
    let later = call(
        &s,
        "samples.add",
        json!({ "paths": [variant(&dir, "copy two.fcs", 2)] }),
    );
    let third = later["added"][0].as_u64().unwrap();
    assert_eq!(later["state"]["undo"], "Add sample copy two.fcs");
    assert_eq!(ids(&group(&s, copies)["members"]), vec![second, third]);
    assert_eq!(gates(&s, third), 1);
    call(&s, "history.undo", json!({}));
    assert_eq!(call(&s, "samples.list", json!({})).as_array().unwrap().len(), 2);
    call(&s, "history.redo", json!({}));
    assert_eq!(gates(&s, third), 1);

    // Taking a fitting sample out by hand holds, and so does putting one in.
    let out = call(
        &s,
        "groups.remove_samples",
        json!({ "group": copies, "samples": [third] }),
    );
    assert_eq!(out["label"], "Remove 1 sample from group Copies");
    assert_eq!(ids(&group(&s, copies)["members"]), vec![second]);
    assert_eq!(gates(&s, third), 1, "the sample keeps its gates");
    call(
        &s,
        "groups.add_samples",
        json!({ "group": copies, "samples": [first, third, 999_999] }),
    );
    assert_eq!(ids(&group(&s, copies)["members"]), vec![first, second, third]);
    let again = call(
        &s,
        "groups.add_samples",
        json!({ "group": copies, "samples": [first] }),
    );
    assert_eq!(again["done"], false);

    // No longer live: the members stay.
    let renamed = call(
        &s,
        "groups.update",
        json!({ "group": copies, "name": "Replicates", "live": false }),
    );
    assert_eq!(renamed["label"], "Rename group Copies to Replicates");
    assert_eq!(ids(&group(&s, copies)["members"]), vec![first, second, third]);

    // Groups are in the file.
    call(&s, "workspace.close", json!({}));
    call(&s, "workspace.open", json!({ "path": path }));
    let row = group(&s, copies);
    assert_eq!(row["name"], "Replicates");
    assert_eq!(row["gates"], 1);

    // Removing the group leaves the samples' gates, and undo brings the
    // group back with its own.
    let removed = call(&s, "groups.remove", json!({ "group": copies }));
    assert_eq!(removed["label"], "Remove group Replicates");
    assert!(call(&s, "groups.list", json!({})).as_array().unwrap().is_empty());
    assert_eq!(gates(&s, second), 1);
    call(&s, "history.undo", json!({}));
    assert_eq!(group(&s, copies)["gates"], 1);
}

#[test]
fn groups_are_made_from_the_values_of_a_keyword() {
    let dir = scratch("keyword");
    let s = Session::new(SessionConfig::under(dir.join("app")));
    call(&s, "workspace.create", json!({ "path": dir.join("w.flowgo") }));
    call(
        &s,
        "samples.add",
        json!({ "paths": [variant(&dir, "a.fcs", 1), variant(&dir, "b.fcs", 2)] }),
    );
    let keywords = call(&s, "groups.keywords", json!({}));
    let name = keywords
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["keyword"] == "NAME")
        .unwrap();
    assert_eq!(name["values"], 2);

    call(&s, "groups.create", json!({ "name": "a.fcs" }));
    let made = call(&s, "groups.by_keyword", json!({ "keyword": "name" }));
    // The name a.fcs is taken, so only b.fcs gets a group.
    assert_eq!(made["label"], "Create group b.fcs");
    assert_eq!(made["ids"].as_array().unwrap().len(), 1);
    let row = group(&s, made["ids"][0].as_u64().unwrap());
    assert_eq!(row["members"].as_array().unwrap().len(), 1);
    assert_eq!(row["criteria"][0]["test"], "equals");
    assert_eq!(
        code(&s, "groups.by_keyword", json!({ "keyword": "$NOPE" })),
        "invalid"
    );
}

/// The populations of a sample as (name, parent name, gate) rows.
fn tree(session: &Session, sample: u64) -> Vec<(String, Option<String>, Value)> {
    let reply = call(session, "gates.tree", json!({ "sample": sample }));
    let rows = reply["populations"].as_array().unwrap().clone();
    let name_of = |id: &Value| {
        rows.iter()
            .find(|row| row["id"] == *id)
            .map(|row| row["name"].as_str().unwrap().to_owned())
    };
    let mut out: Vec<_> = rows
        .iter()
        .map(|row| {
            (
                row["name"].as_str().unwrap().to_owned(),
                name_of(&row["parent"]),
                row["gate"].clone(),
            )
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn square(size: f64) -> Value {
    json!({ "type": "polygon", "x": 0, "y": 1,
            "vertices": [[0.0, 0.0], [size, 0.0], [size, size], [0.0, size]] })
}

#[test]
fn a_synchronized_group_changes_a_gate_on_every_member() {
    let dir = scratch("sync");
    let s = Session::new(SessionConfig::under(dir.join("app")));
    call(&s, "workspace.create", json!({ "path": dir.join("w.flowgo") }));
    let added = call(
        &s,
        "samples.add",
        json!({ "paths": [fixture(), variant(&dir, "b.fcs", 1), variant(&dir, "c.fcs", 2),
                          variant(&dir, "d.fcs", 4)] }),
    );
    let [a, b, c, outside] = [0, 1, 2, 3].map(|i| added["added"][i].as_u64().unwrap());
    let made = call(
        &s,
        "groups.create",
        json!({ "name": "Sync", "live": false, "samples": [a, b, c] }),
    );
    let sync = made["ids"][0].as_u64().unwrap();
    assert_eq!(group(&s, sync)["synchronized"], false);

    // Not synchronized yet: a gate stays on its sample.
    call(
        &s,
        "gates.add",
        json!({ "sample": c, "name": "Own", "gate": square(10.0) }),
    );
    assert_eq!(gates(&s, a), 0);

    call(
        &s,
        "groups.update",
        json!({ "group": sync, "synchronized": true }),
    );
    assert_eq!(group(&s, sync)["synchronized"], true);

    // A gate drawn on one member goes to every member and the group.
    call(
        &s,
        "gates.add",
        json!({ "sample": a, "name": "Cells", "gate": square(1e5) }),
    );
    let cells = |sample| {
        tree(&s, sample)
            .into_iter()
            .find(|row| row.0 == "Cells")
            .map(|row| row.2)
    };
    assert_eq!(cells(b), Some(square(1e5)));
    assert_eq!(cells(c), Some(square(1e5)));
    assert_eq!(cells(outside), None);
    assert_eq!(group(&s, sync)["gates"], 1);
    // A member's own gate, which the group never had, stays.
    assert_eq!(gates(&s, c), 2);

    // An edit on another member moves the gate everywhere, keeping its id.
    let id_on_a = |s: &Session| {
        call(s, "gates.tree", json!({ "sample": a }))["populations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == "Cells")
            .map(|row| row["id"].as_u64().unwrap())
    };
    let before = id_on_a(&s);
    let b_cells = call(&s, "gates.tree", json!({ "sample": b }))["populations"][0]["id"].clone();
    call(
        &s,
        "gates.edit",
        json!({ "sample": b, "edits": [{ "id": b_cells, "gate": square(5e4) }] }),
    );
    assert_eq!(cells(a), Some(square(5e4)));
    assert_eq!(cells(c), Some(square(5e4)));
    assert_eq!(id_on_a(&s), before);

    // A gate below it, then a rename on a third member, carry to all.
    let a_cells = before.unwrap();
    call(
        &s,
        "gates.add",
        json!({ "sample": a, "name": "Small", "parent": a_cells, "gate": square(100.0) }),
    );
    let c_cells = call(&s, "gates.tree", json!({ "sample": c }))["populations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "Cells")
        .unwrap()["id"]
        .clone();
    let renamed = call(
        &s,
        "gates.rename",
        json!({ "sample": c, "id": c_cells, "name": "Live" }),
    );
    assert_eq!(renamed["label"], "Rename gate Cells to Live on A01, c");
    for sample in [a, b, c] {
        let rows = tree(&s, sample);
        assert!(rows.iter().any(|row| row.0 == "Live"), "{rows:?}");
        assert!(!rows.iter().any(|row| row.0 == "Cells"), "{rows:?}");
        assert!(
            rows.iter()
                .any(|row| row.0 == "Small" && row.1.as_deref() == Some("Live")),
            "{rows:?}"
        );
    }
    assert_eq!(gates(&s, c), 3);

    // Removing it on one member removes it, and what hangs on it, on all;
    // one undo brings it back everywhere.
    let a_live = call(&s, "gates.tree", json!({ "sample": a }))["populations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "Live")
        .unwrap()["id"]
        .clone();
    call(&s, "gates.remove", json!({ "sample": a, "ids": [a_live] }));
    assert_eq!(gates(&s, a), 0);
    assert_eq!(gates(&s, b), 0);
    assert_eq!(gates(&s, c), 1);
    assert_eq!(group(&s, sync)["gates"], 0);
    call(&s, "history.undo", json!({}));
    assert_eq!(gates(&s, b), 2);
    assert_eq!(gates(&s, c), 3);

    // Turned off, edits stay on their sample again.
    call(
        &s,
        "groups.update",
        json!({ "group": sync, "synchronized": false }),
    );
    call(
        &s,
        "gates.add",
        json!({ "sample": a, "name": "Alone", "gate": square(10.0) }),
    );
    assert_eq!(gates(&s, a), 3);
    assert_eq!(gates(&s, b), 2);
}
