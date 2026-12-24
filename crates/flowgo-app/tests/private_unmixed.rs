//! A check on real spectral FCS files, which are private data and so are
//! not in the repository. It runs only when `FLOWGO_FCS_DIR` names a folder
//! of FCS files:
//!
//! ```sh
//! FLOWGO_FCS_DIR=/data/plates [FLOWGO_PICK=P08_] [FLOWGO_WSP_OUT=/data/out.wsp] \
//!   cargo test --release -p flowgo-app --test private_unmixed -- --nocapture
//! ```
//!
//! It unmixes the files whose names contain `FLOWGO_PICK`, with controls
//! found in the cells of all the files, places the usual gates and a gate
//! on every unmixed result, saves the workspace for FlowJo and reads it
//! back. Every count, axis and label must be the same. It prints totals
//! only.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use flowgo_app::assistant::call_tool;
use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use serde_json::{Value, json};

fn call(session: &Session, command: &str, arguments: Value) -> Value {
    match dispatch(session, command, arguments) {
        Ok(Reply::Json(value)) => value,
        Ok(Reply::Frame(_)) => panic!("{command} sent a frame"),
        Err(e) => panic!("{command} failed: {e}"),
    }
}

fn tool(session: &Session, name: &str, arguments: Value) -> Value {
    let outcome = call_tool(session, "mcp", name, arguments);
    assert!(!outcome.error, "{name}: {}", outcome.text);
    serde_json::from_str(&outcome.text).unwrap()
}

/// The parameters with labels and axes, and the populations with counts
/// and the median of each unmixed result, sample by sample.
fn facts(session: &Session, samples: &[u64]) -> Vec<(Value, Vec<Value>)> {
    samples
        .iter()
        .map(|sample| {
            let scales = call(session, "scales.list", json!({ "sample": sample }));
            let scales = scales.as_array().unwrap();
            let axes = scales
                .iter()
                .map(|row| json!([row["name"], row["label"], row["scale"]]))
                .collect();
            let results: Vec<&Value> = scales.iter().filter(|row| row["calculated"] == true).collect();
            let tree = call(session, "gates.tree", json!({ "sample": sample }));
            let populations = tree["populations"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| {
                    let requests: Vec<Value> = results
                        .iter()
                        .map(|result| {
                            json!({ "population": row["id"], "stat": "median", "parameter": result["index"] })
                        })
                        .collect();
                    let medians = call(
                        session,
                        "stats.compute",
                        json!({ "sample": sample, "requests": requests }),
                    );
                    json!([row["name"], row["count"], medians["values"]])
                })
                .collect();
            (axes, populations)
        })
        .collect()
}

#[test]
fn an_unmixed_plate_goes_to_flowjo_and_comes_back() {
    let Some(folder) = std::env::var_os("FLOWGO_FCS_DIR").map(PathBuf::from) else {
        eprintln!("FLOWGO_FCS_DIR is not set; nothing checked.");
        return;
    };
    let pick = std::env::var("FLOWGO_PICK").unwrap_or_default();
    let dir = std::env::temp_dir().join(format!("flowgo-private-unmixed-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let mut paths: Vec<PathBuf> = fs::read_dir(&folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e.eq_ignore_ascii_case("fcs")))
        .collect();
    paths.sort();
    let session = Session::new(SessionConfig::under(dir.join("app")));
    call(
        &session,
        "workspace.create",
        json!({ "path": dir.join("w.flowgo") }),
    );
    let added = call(&session, "samples.add", json!({ "paths": paths }))["added"].clone();
    let picked: Vec<u64> = added
        .as_array()
        .unwrap()
        .iter()
        .zip(&paths)
        .filter(|(_, path)| path.file_name().unwrap().to_string_lossy().contains(&pick))
        .map(|(id, _)| id.as_u64().unwrap())
        .collect();

    let started = Instant::now();
    let found = tool(
        &session,
        "propose_controls",
        json!({ "samples": picked, "look_at_cells": true, "look_everywhere": true }),
    );
    let controls: Vec<Value> = found["controls"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| match row[3].as_str() {
            Some("unstained") => json!({ "sample": row[0], "use": "unstained" }),
            _ => json!({ "sample": row[0], "use": "stain", "stain": row[4] }),
        })
        .collect();
    let done = tool(
        &session,
        "unmix_plate",
        json!({ "samples": picked, "controls": controls, "method": "spectral" }),
    );
    println!(
        "{} of {} samples unmixed with {} controls in {:.1?}",
        done["assigned"],
        picked.len(),
        controls.len(),
        started.elapsed()
    );
    assert_eq!(done["assigned"], picked.len());

    tool(&session, "auto_gate_samples", json!({ "samples": picked }));
    // A range on each result, from the sample's own median up.
    for sample in &picked {
        let scales = call(&session, "scales.list", json!({ "sample": sample }));
        for row in scales.as_array().unwrap() {
            if row["calculated"] != true {
                continue;
            }
            let median = call(
                &session,
                "stats.compute",
                json!({ "sample": sample, "requests": [{ "stat": "median", "parameter": row["index"] }] }),
            )["values"][0]
                .clone();
            call(
                &session,
                "gates.add",
                json!({ "sample": sample, "name": format!("Upper {}", row["index"]), "parent": null,
                        "gate": { "type": "range", "x": row["index"], "range": { "min": median } } }),
            );
        }
    }
    let before = facts(&session, &picked);

    let wsp = std::env::var_os("FLOWGO_WSP_OUT").map_or_else(|| dir.join("saved.wsp"), PathBuf::from);
    let started = Instant::now();
    let saved = call(&session, "flowjo.save", json!({ "path": wsp }));
    println!(
        "saved {} samples, {} populations, {} bytes in {:.1?}; {} notes",
        saved["samples"],
        saved["populations"],
        saved["bytes"],
        started.elapsed(),
        saved["notes"].as_array().unwrap().len()
    );

    let back = Session::new(SessionConfig::under(dir.join("back")));
    let report = call(
        &back,
        "flowjo.import",
        json!({ "path": wsp, "folders": [folder], "target": dir.join("back.flowgo") }),
    );
    assert_eq!(report["skipped"], json!([]));
    let same: Vec<u64> = report["added"]
        .as_array()
        .unwrap()
        .iter()
        .zip(added.as_array().unwrap())
        .filter(|(_, first)| picked.contains(&first.as_u64().unwrap()))
        .map(|(id, _)| id.as_u64().unwrap())
        .collect();
    let after = facts(&back, &same);
    let (mut populations, mut equal, mut empty, mut axes) = (0, 0, 0, 0);
    for ((axes_before, was), (axes_after, is)) in before.iter().zip(&after) {
        axes += usize::from(axes_before == axes_after);
        assert_eq!(was.len(), is.len(), "every population came back");
        for (was, is) in was.iter().zip(is) {
            populations += 1;
            empty += usize::from(was[1].as_u64().is_none_or(|count| count == 0));
            equal += usize::from(was == is);
        }
    }
    println!(
        "{equal} of {populations} populations have the same count and medians ({empty} of them empty); \
         {axes} of {} samples have the same parameters, labels and axes",
        before.len()
    );
    let _ = fs::remove_dir_all(&dir);
    assert_eq!((equal, axes), (populations, before.len()));
}
