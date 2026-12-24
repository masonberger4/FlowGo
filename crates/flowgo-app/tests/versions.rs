//! Named versions and copies of a workspace, the way the interface asks for
//! them, on the public FCS files.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use serde_json::{Value, json};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../flowgo-fcs/tests/data/public")
        .join(name)
}

/// A fresh, empty folder.
fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "flowgo-app-versions-{name}-{}-{}",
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

/// A workspace with one gated sample.
fn workspace(name: &str) -> (Session, PathBuf, u64) {
    let dir = scratch(name);
    let session = Session::new(SessionConfig::under(dir.join("app")));
    call(
        &session,
        "workspace.create",
        json!({ "path": dir.join("Work.flowgo") }),
    );
    let added = call(
        &session,
        "samples.add",
        json!({ "paths": [fixture("fortessa_fcs3.0_float_be.fcs")] }),
    );
    let sample = added["added"][0].as_u64().unwrap();
    gate(&session, sample, "Cells", 100_000.0);
    (session, dir, sample)
}

fn gate(session: &Session, sample: u64, name: &str, side: f64) {
    call(
        session,
        "gates.add",
        json!({ "sample": sample, "name": name, "gate": { "type": "polygon", "x": 0, "y": 1,
            "vertices": [[0.0, 0.0], [side, 0.0], [side, side], [0.0, side]] } }),
    );
}

/// Every population of the sample with its count, as the engine has it.
fn tree(session: &Session, sample: u64) -> Value {
    call(session, "gates.tree", json!({ "sample": sample }))["populations"].clone()
}

#[test]
fn going_back_brings_the_gates_and_samples_of_the_version() {
    let (s, dir, sample) = workspace("back");
    let before = tree(&s, sample);
    assert_eq!(call(&s, "versions.list", Value::Null), json!([]));
    let saved = call(&s, "versions.save", json!({ "name": "One gate" }));
    let id = saved[0]["id"].clone();
    assert_eq!(saved[0]["current"], true);

    gate(&s, sample, "More", 50_000.0);
    let work = tree(&s, sample);
    assert_ne!(work, before);
    call(&s, "samples.remove", json!({ "ids": [sample] }));

    let went = call(&s, "versions.restore", json!({ "id": id }));
    assert_eq!(went["done"], true);
    assert_eq!(went["kept"]["name"], "Before going back to One gate");
    assert_eq!(went["state"]["samples"], 1);
    assert_eq!(went["state"]["undo"], "Go back to version One gate");
    assert_eq!(tree(&s, sample), before);

    // Undo leads forward again, to the workspace without the sample.
    let undone = call(&s, "history.undo", Value::Null);
    assert_eq!(undone["state"]["samples"], 0);
    call(&s, "history.undo", Value::Null);
    assert_eq!(tree(&s, sample), work);

    // The engine's own copy is what a fresh opening reads.
    call(&s, "versions.restore", json!({ "id": id }));
    let path = dir.join("Work.flowgo");
    call(&s, "workspace.close", Value::Null);
    call(&s, "workspace.open", json!({ "path": path }));
    assert_eq!(tree(&s, sample), before);
    assert_eq!(call(&s, "versions.restore", json!({ "id": id }))["done"], false);
}

#[test]
fn what_cannot_be_done_with_a_version_is_said() {
    let (s, _, _) = workspace("refused");
    assert_eq!(code(&s, "versions.save", json!({ "name": " " })), "invalid");
    assert_eq!(code(&s, "versions.restore", json!({ "id": 7 })), "not_found");
    let saved = call(&s, "versions.save", json!({ "name": "A" }));
    let left = call(&s, "versions.remove", json!({ "id": saved[0]["id"] }));
    assert_eq!(left, json!([]));
    call(&s, "workspace.close", Value::Null);
    assert_eq!(code(&s, "versions.list", Value::Null), "no_workspace");
}

#[test]
fn a_copy_opens_with_the_same_work_and_replaces_nothing() {
    let (s, dir, sample) = workspace("copy");
    let work = tree(&s, sample);
    let copy = dir.join("Copy.flowgo");
    let original = dir.join("Work.flowgo");
    call(&s, "workspace.copy", json!({ "path": copy }));
    // Still in the first workspace.
    assert_eq!(call(&s, "workspace.state", Value::Null)["name"], "Work");
    gate(&s, sample, "Later", 50_000.0);
    assert_eq!(code(&s, "workspace.copy", json!({ "path": copy })), "exists");
    assert_eq!(code(&s, "workspace.copy", json!({ "path": original })), "exists");

    call(&s, "workspace.open", json!({ "path": copy }));
    assert_eq!(tree(&s, sample), work);
    // A copy asked for in the workspace that was open before is not made.
    let late = dir.join("Late.flowgo");
    assert_eq!(
        code(
            &s,
            "workspace.copy",
            json!({ "path": late, "$workspace": original.display().to_string() })
        ),
        "other_workspace"
    );
    assert!(!late.exists());
}
