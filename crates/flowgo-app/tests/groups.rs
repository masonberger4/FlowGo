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
