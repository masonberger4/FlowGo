//! Keyword editing through the app's commands: listed from the file, set on
//! several samples in one step, used by group rules, reverted and undone.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use serde_json::{Value, json};

const SAMPLE: &str = "fortessa_fcs3.0_float_be.fcs";

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../flowgo-fcs/tests/data/public")
        .join(name)
}

fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "flowgo-keywords-{name}-{}-{}",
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

/// A workspace with two samples, and their ids.
fn workspace(name: &str) -> (Session, u64, u64) {
    let dir = scratch(name);
    let copy = fixture("cytek_xp5_fcs3.0_int24.fcs");
    let session = Session::new(SessionConfig::under(dir.join("app")));
    call(
        &session,
        "workspace.create",
        json!({ "path": dir.join("w.flowgo") }),
    );
    let report = call(
        &session,
        "samples.add",
        json!({ "paths": [fixture(SAMPLE), copy] }),
    );
    let first = report["added"][0].as_u64().unwrap();
    let second = report["added"][1].as_u64().unwrap();
    (session, first, second)
}

fn entry(session: &Session, sample: u64, name: &str) -> Option<Value> {
    let listed = call(session, "keywords.list", json!({ "sample": sample }));
    assert_eq!(listed["file_read"], true);
    listed["keywords"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"].as_str().unwrap().eq_ignore_ascii_case(name))
        .cloned()
}

#[test]
fn the_file_keywords_are_listed_and_layout_keywords_are_locked() {
    let (s, first, _) = workspace("list");
    let par = entry(&s, first, "$PAR").unwrap();
    assert_eq!(par["locked"], true);
    assert_eq!(par["edited"], false);
    assert_eq!(par["value"], par["file_value"]);
    assert_eq!(
        code(
            &s,
            "keywords.set",
            json!({ "samples": [first], "name": "$par", "value": "3" })
        ),
        "invalid"
    );
    assert_eq!(
        code(
            &s,
            "keywords.set",
            json!({ "samples": [first], "name": "$P1N", "value": "X" })
        ),
        "invalid"
    );
    assert_eq!(
        code(
            &s,
            "keywords.set",
            json!({ "samples": [first], "name": "TREATMENT", "value": " " })
        ),
        "invalid"
    );
    assert_eq!(
        code(
            &s,
            "keywords.set",
            json!({ "samples": [99], "name": "TREATMENT", "value": "a" })
        ),
        "not_found"
    );
    assert_eq!(code(&s, "keywords.list", json!({ "sample": 99 })), "not_found");
}

#[test]
fn a_keyword_set_on_two_samples_is_one_step_and_groups_see_it() {
    let (s, first, second) = workspace("set");
    let report = call(
        &s,
        "keywords.set",
        json!({ "samples": [second, first, first], "name": "Treatment", "value": "Drug A" }),
    );
    assert_eq!(report["done"], true);
    assert_eq!(report["label"], "Set keyword Treatment on 2 samples");
    for sample in [first, second] {
        let row = entry(&s, sample, "TREATMENT").unwrap();
        assert_eq!(row["value"], "Drug A");
        assert_eq!(row["edited"], true);
        assert_eq!(row["file_value"], Value::Null);
    }
    // The same value again changes nothing.
    let again = call(
        &s,
        "keywords.set",
        json!({ "samples": [first], "name": "Treatment", "value": "Drug A" }),
    );
    assert_eq!(again["done"], false);

    // Group rules and the keyword list read the edit.
    let keywords = call(&s, "groups.keywords", json!({}));
    assert!(
        keywords
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["keyword"] == "TREATMENT")
    );
    let made = call(
        &s,
        "groups.create",
        json!({ "name": "Drug", "colour": "#3366CC",
                "criteria": [{ "keyword": "treatment", "test": "equals", "value": "drug a" }] }),
    );
    let groups = call(&s, "groups.list", json!({}));
    let id = made["ids"][0].as_u64().unwrap();
    let group = groups.as_array().unwrap().iter().find(|g| g["id"] == id).unwrap();
    assert_eq!(group["members"].as_array().unwrap().len(), 2);

    // Undo takes both samples' edits back at once.
    call(&s, "history.undo", json!({}));
    call(&s, "history.undo", json!({}));
    assert!(entry(&s, first, "TREATMENT").is_none());
    assert!(entry(&s, second, "TREATMENT").is_none());
    call(&s, "history.redo", json!({}));
    assert_eq!(entry(&s, second, "TREATMENT").unwrap()["value"], "Drug A");
}

#[test]
fn an_edited_file_keyword_reverts_to_the_file_value() {
    let (s, first, _) = workspace("revert");
    let original = entry(&s, first, "$FIL").unwrap();
    call(
        &s,
        "keywords.set",
        json!({ "samples": [first], "name": "$fil", "value": "renamed.fcs" }),
    );
    let edited = entry(&s, first, "$FIL").unwrap();
    assert_eq!(edited["value"], "renamed.fcs");
    assert_eq!(edited["edited"], true);
    assert_eq!(edited["file_value"], original["value"]);
    let listed = call(&s, "keywords.list", json!({ "sample": first }));
    let fil_rows = listed["keywords"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["name"].as_str().unwrap().eq_ignore_ascii_case("$FIL"))
        .count();
    assert_eq!(fil_rows, 1);

    let reverted = call(
        &s,
        "keywords.revert",
        json!({ "samples": [first], "name": "$FIL" }),
    );
    assert_eq!(reverted["label"], format!("Revert keyword $FIL on {SAMPLE}"));
    assert_eq!(entry(&s, first, "$FIL").unwrap(), original);
    let nothing = call(
        &s,
        "keywords.revert",
        json!({ "samples": [first], "name": "$FIL" }),
    );
    assert_eq!(nothing["done"], false);
}

/// The keywords a saved `.wsp` holds for each sample, by sample name.
fn saved_keywords(path: &Path) -> Vec<(String, Vec<(String, String)>)> {
    let workspace = flowgo_wsp::read_file(path).unwrap();
    let mut file = fs::File::open(path).unwrap();
    workspace
        .samples
        .iter()
        .map(|sample| {
            let mut found = Vec::new();
            flowgo_wsp::read_keywords(&mut file, sample, |name, value| {
                found.push((name.to_owned(), value.to_owned()));
            })
            .unwrap();
            (sample.name.clone(), found)
        })
        .collect()
}

fn value<'a>(keywords: &'a [(String, String)], name: &str) -> Option<&'a str> {
    keywords
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

#[test]
fn edits_on_samples_from_a_flowjo_workspace_are_saved_for_flowjo() {
    let (session, _, _) = workspace("flowjo");
    let dir = scratch("flowjo-files");
    // A workspace saved for FlowJo, then opened as one.
    let made = dir.join("made.wsp");
    call(&session, "flowjo.save", json!({ "path": made }));
    let before = saved_keywords(&made);
    let opened = Session::new(SessionConfig::under(dir.join("app")));
    let report = call(
        &opened,
        "flowjo.import",
        json!({ "path": made, "target": dir.join("opened.flowgo") }),
    );
    let ids: Vec<u64> = report["added"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_u64().unwrap())
        .collect();
    assert_eq!(ids.len(), 2);

    call(
        &opened,
        "keywords.set",
        json!({ "samples": [ids[0]], "name": "Treatment", "value": "drug <A> & \"B\"" }),
    );
    // A keyword the file has, named in another case.
    assert!(value(&before[0].1, "$CYT").is_some(), "the file has $CYT");
    call(
        &opened,
        "keywords.set",
        json!({ "samples": [ids[0]], "name": "$cyt", "value": "Edited" }),
    );

    let again = dir.join("again.wsp");
    let saved = call(&opened, "flowjo.save", json!({ "path": again }));
    assert!(
        !saved["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| note.as_str().unwrap().contains("eyword")),
        "{saved}"
    );
    let after = saved_keywords(&again);
    assert_eq!(after.len(), 2);
    let edited = after.iter().find(|(name, _)| *name == before[0].0).unwrap();
    let other = after.iter().find(|(name, _)| *name == before[1].0).unwrap();
    assert_eq!(value(&edited.1, "Treatment"), Some("drug <A> & \"B\""));
    assert_eq!(value(&edited.1, "$CYT"), Some("Edited"));
    // Edited in place: the keyword keeps its place and its name's case,
    // and only the new one is added.
    assert_eq!(edited.1.len(), before[0].1.len() + 1);
    let at = |list: &[(String, String)]| list.iter().position(|(key, _)| key == "$CYT");
    assert_eq!(at(&edited.1), at(&before[0].1));
    // The other sample's keywords are as they were.
    assert_eq!(other.1, before[1].1);
}
