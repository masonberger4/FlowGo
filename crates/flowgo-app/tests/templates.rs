//! Workspace templates through the interface's commands, on the public FCS
//! files.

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
        "flowgo-templates-{name}-{}-{}",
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
fn a_template_gives_new_samples_the_groups_and_gates() {
    let dir = scratch("template");
    let s = Session::new(SessionConfig::under(dir.join("app")));
    let path = dir.join("w.flowgo");
    call(&s, "workspace.create", json!({ "path": path }));
    let added = call(
        &s,
        "samples.add",
        json!({ "paths": [fixture(), variant(&dir, "copy one.fcs", 1)] }),
    );
    let first = added["added"][0].as_u64().unwrap();
    let second = added["added"][1].as_u64().unwrap();
    let made = call(
        &s,
        "groups.create",
        json!({ "name": "Copies",
                "criteria": [{ "keyword": "name", "test": "contains", "value": "copy" }] }),
    );
    let copies = made["ids"][0].as_u64().unwrap();
    call(
        &s,
        "gates.add",
        json!({ "sample": first, "name": "Cells",
                "gate": { "type": "polygon", "x": 0, "y": 1,
                          "vertices": [[0.0, 0.0], [1e5, 0.0], [1e5, 1e5], [0.0, 1e5]] } }),
    );
    call(&s, "groups.apply", json!({ "group": copies, "from": first }));
    call(
        &s,
        "groups.add_samples",
        json!({ "group": copies, "samples": [first] }),
    );
    assert_eq!(ids(&group(&s, copies)["members"]), vec![first, second]);

    // Saving a template leaves the workspace as it was.
    let template = dir.join("Copies.flowgot");
    let before = call(&s, "workspace.state", json!({}));
    let saved = call(&s, "templates.save", json!({ "path": template }));
    assert_eq!(saved["counts"]["groups"], 1);
    assert_eq!(saved["counts"]["populations"], 1);
    assert_eq!(call(&s, "workspace.state", json!({})), before);
    assert_eq!(code(&s, "templates.save", json!({ "path": path })), "invalid");
    // Saving again replaces the template.
    call(&s, "templates.save", json!({ "path": template }));
    assert!(!dir.join("Copies.flowgot.tmp").exists());

    // A new workspace from it has the group and its gate, and no sample.
    let fresh = dir.join("fresh.flowgo");
    let applied = call(
        &s,
        "templates.create",
        json!({ "template": template, "path": fresh }),
    );
    assert_eq!(applied["counts"]["groups"], 1);
    assert_eq!(applied["state"]["samples"], 0);
    assert_eq!(applied["state"]["undo"], "Start from template Copies");
    assert_eq!(
        call(&s, "workspace.state", json!({}))["path"],
        fresh.display().to_string()
    );
    let row = group(&s, copies);
    assert_eq!(row["name"], "Copies");
    assert_eq!(row["gates"], 1);
    assert!(
        ids(&row["members"]).is_empty(),
        "hand-picked samples are left behind"
    );

    // Samples added to it join the group and get its gate, and their ids
    // are new ones.
    let later = call(
        &s,
        "samples.add",
        json!({ "paths": [fixture(), variant(&dir, "copy two.fcs", 2)] }),
    );
    let plain = later["added"][0].as_u64().unwrap();
    let copy = later["added"][1].as_u64().unwrap();
    assert!(plain > copies && copy > copies);
    assert_eq!(ids(&group(&s, copies)["members"]), vec![copy]);
    assert_eq!(gates(&s, copy), 1);
    assert_eq!(gates(&s, plain), 0);
    // A new gate does not take an id the template's gate has.
    call(
        &s,
        "gates.add",
        json!({ "sample": plain, "name": "Other",
                "gate": { "type": "polygon", "x": 0, "y": 1,
                          "vertices": [[0.0, 0.0], [1e4, 0.0], [1e4, 1e4], [0.0, 1e4]] } }),
    );
    assert_eq!(gates(&s, plain), 1);
    assert_eq!(gates(&s, copy), 1);
    assert_eq!(group(&s, copies)["gates"], 1);

    // A workspace is never replaced, and a missing template is reported.
    assert_eq!(
        code(
            &s,
            "templates.create",
            json!({ "template": template, "path": fresh })
        ),
        "exists"
    );
    assert_eq!(
        code(
            &s,
            "templates.create",
            json!({ "template": dir.join("none.flowgot"), "path": dir.join("x.flowgo") })
        ),
        "not_found"
    );

    // Any workspace serves as a template, and the source is unchanged.
    let third = dir.join("third.flowgo");
    let from_workspace = call(&s, "templates.create", json!({ "template": path, "path": third }));
    assert_eq!(from_workspace["counts"]["groups"], 1);
    assert_eq!(from_workspace["state"]["samples"], 0);
    call(&s, "workspace.open", json!({ "path": path }));
    assert_eq!(call(&s, "workspace.state", json!({}))["samples"], 2);
    assert_eq!(gates(&s, second), 1);
}
