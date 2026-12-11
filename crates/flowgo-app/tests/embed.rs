//! t-SNE, UMAP and FlowSOM through the app's commands: run, plotted,
//! gated, computed again from a cold cache, removed and undone.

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
        "flowgo-embed-{name}-{}-{}",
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

/// A frame's header and its counts.
fn frame(session: &Session, arguments: Value) -> (Value, Vec<u32>) {
    match dispatch(session, "plot.frame", arguments) {
        Ok(Reply::Frame(frame)) => {
            let counts = frame
                .data
                .chunks_exact(4)
                .map(|bytes| u32::from_le_bytes(bytes.try_into().unwrap()))
                .collect();
            (frame.header, counts)
        }
        other => panic!("plot.frame gave {other:?}"),
    }
}

/// A workspace with the sample in it, and the sample's id.
fn workspace(name: &str) -> (Session, PathBuf, u64) {
    let dir = scratch(name);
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

fn names(session: &Session, sample: u64) -> Vec<String> {
    call(session, "scales.list", json!({ "sample": sample }))
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["name"].as_str().unwrap().to_owned())
        .collect()
}

/// A polygon gate around the whole default axis of two run outputs, and
/// the count of the population it makes.
fn gate_all(s: &Session, id: u64, x: usize, y: usize, outputs: &Value) -> (u64, u64) {
    let (x0, x1) = (
        outputs[0]["min"].as_f64().unwrap(),
        outputs[0]["max"].as_f64().unwrap(),
    );
    let (y0, y1) = (
        outputs[1]["min"].as_f64().unwrap(),
        outputs[1]["max"].as_f64().unwrap(),
    );
    let gate = json!({ "type": "polygon", "x": x, "y": y,
        "vertices": [[x0, y0], [x1, y0], [x1, y1], [x0, y1]] });
    let added = call(
        s,
        "gates.add",
        json!({ "sample": id, "name": "All", "gate": gate }),
    );
    let population = added["ids"][0].as_u64().unwrap();
    (population, count(s, id, population))
}

fn count(s: &Session, id: u64, population: u64) -> u64 {
    let tree = call(s, "gates.tree", json!({ "sample": id }));
    tree["populations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"].as_u64() == Some(population))
        .unwrap()["count"]
        .as_u64()
        .unwrap()
}

fn tsne(s: &Session, id: u64, events: u64) -> Value {
    call(
        s,
        "embed.run",
        json!({ "sample": id, "parameters": [2, 3, 4, 5, 6], "method": "tsne",
                "iterations": 300, "events": events, "seed": 7 }),
    )
}

#[test]
fn runs_become_parameters_that_plot_gate_and_come_back() {
    let (s, dir, id) = workspace("runs");
    let before = names(&s, id).len();

    // Bad settings and parameters are refused, and nothing is stored.
    assert_eq!(
        code(
            &s,
            "embed.run",
            json!({ "sample": id, "parameters": [0], "method": "tsne", "perplexity": 1 })
        ),
        "invalid"
    );
    assert_eq!(
        code(
            &s,
            "embed.run",
            json!({ "sample": id, "parameters": [99], "method": "umap" })
        ),
        "invalid"
    );
    assert_eq!(names(&s, id).len(), before);

    // t-SNE on 1,000 events makes TSNE_X and TSNE_Y.
    let run = tsne(&s, id, 1000);
    assert_eq!(run["record"]["used"], 1000);
    let all = names(&s, id);
    assert_eq!(&all[before..], ["TSNE_X", "TSNE_Y"]);
    let outputs = run["record"]["outputs"].clone();

    // Only the events that were mapped have values: a gate around the
    // whole map holds exactly them, and the plot shows exactly them.
    let (mapped, n) = gate_all(&s, id, before, before + 1, &outputs);
    assert_eq!(n, 1000);
    let (header, counts) = frame(
        &s,
        json!({ "sample": id, "x": before, "y": before + 1, "bins": 32 }),
    );
    assert_eq!(
        counts.iter().map(|c| u64::from(*c)).sum::<u64>(),
        1000,
        "{header}"
    );

    // A second run gets its own names.
    tsne(&s, id, 500);
    assert_eq!(&names(&s, id)[before + 2..], ["TSNE_X_2", "TSNE_Y_2"]);
    assert_eq!(
        call(&s, "embed.list", json!({ "sample": id }))
            .as_array()
            .unwrap()
            .len(),
        2
    );

    // FlowSOM on the mapped population clusters exactly its events.
    let som = call(
        &s,
        "embed.run",
        json!({ "sample": id, "population": mapped, "parameters": [2, 3, 4, 5, 6],
                "method": "flowsom", "xdim": 4, "ydim": 4, "metaclusters": 3 }),
    );
    assert_eq!(som["record"]["used"], 1000);
    let meta = names(&s, id)
        .iter()
        .position(|n| n == "FlowSOM_metacluster")
        .unwrap();
    let som_outputs = &som["record"]["outputs"];
    assert_eq!(som_outputs[0]["min"], 0.0);
    assert!(som_outputs[0]["max"].as_f64().unwrap() <= 4.0);
    let (_, clustered) = gate_all(&s, id, meta, meta + 1, som_outputs);
    assert_eq!(clustered, 1000);

    // UMAP on a few events.
    let umap = call(
        &s,
        "embed.run",
        json!({ "sample": id, "parameters": [2, 3, 4, 5, 6], "method": "umap", "events": 400 }),
    );
    assert_eq!(umap["record"]["used"], 400);
    assert!(names(&s, id).contains(&"UMAP_2".to_owned()));
    assert_eq!(call(&s, "embed.status", json!({}))["running"], false);

    // Removing a run takes its parameters away; undo brings them back.
    let first = call(&s, "embed.list", json!({ "sample": id }))[0]["id"]
        .as_u64()
        .unwrap();
    call(&s, "embed.remove", json!({ "id": first }));
    assert!(!names(&s, id).contains(&"TSNE_X".to_owned()));
    call(&s, "history.undo", json!({}));
    assert_eq!(names(&s, id)[before], "TSNE_X");
    assert_eq!(count(&s, id, mapped), 1000);

    // A session with an empty cache computes the runs again, to the same
    // values: the same events fall in the same gate.
    let stats = |s: &Session| {
        call(
            s,
            "stats.compute",
            json!({ "sample": id, "requests": [
                { "population": mapped, "stat": "mean", "parameter": before },
                { "population": mapped, "stat": "median", "parameter": meta } ] }),
        )["values"]
            .clone()
    };
    let warm = stats(&s);
    call(&s, "workspace.close", json!({}));
    drop(s);
    let cold = Session::new(SessionConfig::under(dir.join("other")));
    call(&cold, "workspace.open", json!({ "path": dir.join("w.flowgo") }));
    assert_eq!(count(&cold, id, mapped), 1000);
    assert_eq!(stats(&cold), warm);
}
