//! Times the engine's part of a plot redraw on one FCS file.
//!
//! ```sh
//! cargo run --release -p flowgo-bench -- synth --out /tmp/synth --files 1 --events 1000000 --params 12
//! cargo run --release -p flowgo-app --example plotbench -- /tmp/synth/synthetic_0001.fcs
//! ```
//!
//! It adds the file to a new workspace in a scratch folder, draws two
//! nested gates, and asks for the frames the interface asks for: all events
//! and a population, as a grid and as a histogram, on linear and on
//! biexponential axes. Each is asked for several times and the fastest and
//! the slowest are printed. The first frame of a parameter also copies its
//! column from the FCS file into the event cache, and is timed apart.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::print_stdout)]

use std::path::PathBuf;
use std::time::Instant;

use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use serde_json::{Value, json};

fn call(session: &Session, command: &str, arguments: Value) -> Value {
    match dispatch(session, command, arguments) {
        Ok(Reply::Json(value)) => value,
        other => panic!("{command} gave {other:?}"),
    }
}

/// Milliseconds one `plot.frame` took, and the events it counted.
fn frame(session: &Session, arguments: &Value) -> (f64, u64) {
    let started = Instant::now();
    let reply = dispatch(session, "plot.frame", arguments.clone());
    let took = started.elapsed().as_secs_f64() * 1e3;
    match reply {
        Ok(Reply::Frame(frame)) => {
            // What the shell does with it before it leaves the engine.
            let bytes = frame.to_bytes();
            assert!(!bytes.is_empty());
            (took, frame.header["shown"].as_u64().unwrap())
        }
        other => panic!("plot.frame gave {other:?}"),
    }
}

fn main() {
    let file = PathBuf::from(std::env::args().nth(1).expect("the path of an FCS file"));
    let dir = std::env::temp_dir().join(format!("flowgo-plotbench-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let session = Session::new(SessionConfig::under(dir.join("app")));
    call(
        &session,
        "workspace.create",
        json!({ "path": dir.join("bench.flowgo") }),
    );
    let report = call(&session, "samples.add", json!({ "paths": [file] }));
    let sample = report["added"][0].as_u64().expect("the file could not be added");

    let scales = call(&session, "scales.list", json!({ "sample": sample }));
    let scales = scales.as_array().unwrap();
    assert!(scales.len() >= 4, "the file needs four parameters");
    let top = |index: usize| match &scales[index]["scale"] {
        scale if scale["type"] == "linear" => scale["max"].as_f64().unwrap(),
        scale if scale["type"] == "biex" => scale["max_range"].as_f64().unwrap(),
        _ => 262_144.0,
    };
    // Linear axes for the first two parameters, whatever their defaults.
    for index in [0, 1] {
        let scale = json!({ "type": "linear", "min": 0.0, "max": top(index) });
        call(
            &session,
            "scales.set",
            json!({ "sample": sample, "parameter": index, "scale": scale }),
        );
    }
    for index in [2, 3] {
        let scale = json!({ "type": "biex", "pos": top(index).log10() - 1.0, "neg": 0.0, "width_basis": -10.0, "max_range": top(index) });
        call(
            &session,
            "scales.set",
            json!({ "sample": sample, "parameter": index, "scale": scale }),
        );
    }

    // The first frames fill the event cache.
    let (cold, events) = frame(&session, &json!({ "sample": sample, "x": 0, "y": 1 }));
    println!("{events} events");
    println!("first frame, columns copied into the cache: {cold:.1} ms");
    frame(&session, &json!({ "sample": sample, "x": 2, "y": 3 }));

    // Two nested gates, each on about half of its parent.
    let (x, y) = (top(0), top(1));
    let outer = json!({ "type": "polygon", "x": 0, "y": 1,
        "vertices": [[0.1 * x, 0.1 * y], [0.8 * x, 0.15 * y], [0.85 * x, 0.8 * y], [0.15 * x, 0.85 * y]] });
    let outer = call(
        &session,
        "gates.add",
        json!({ "sample": sample, "name": "Outer", "gate": outer }),
    )["ids"][0]
        .as_u64()
        .unwrap();
    let inner = json!({ "type": "rectangle", "x": 2, "y": 3,
        "x_range": { "min": top(2) * 0.001, "max": top(2) * 0.6 }, "y_range": { "min": top(3) * 0.001 } });
    let inner = call(
        &session,
        "gates.add",
        json!({ "sample": sample, "name": "Inner", "parent": outer, "gate": inner }),
    )["ids"][0]
        .as_u64()
        .unwrap();
    let started = Instant::now();
    let tree = call(&session, "gates.tree", json!({ "sample": sample }));
    println!(
        "gating tree, two gates evaluated: {:.1} ms ({} and {} events)",
        started.elapsed().as_secs_f64() * 1e3,
        tree["populations"][0]["count"],
        tree["populations"][1]["count"]
    );

    let cases = [
        (
            "all events, linear by linear",
            json!({ "sample": sample, "x": 0, "y": 1 }),
        ),
        (
            "all events, biex by biex",
            json!({ "sample": sample, "x": 2, "y": 3 }),
        ),
        ("all events, histogram, biex", json!({ "sample": sample, "x": 2 })),
        (
            "outer gate, biex by biex",
            json!({ "sample": sample, "x": 2, "y": 3, "population": outer }),
        ),
        (
            "inner gate, linear by biex",
            json!({ "sample": sample, "x": 0, "y": 3, "population": inner }),
        ),
        (
            "inner gate, histogram, linear",
            json!({ "sample": sample, "x": 1, "population": inner }),
        ),
    ];
    for (name, arguments) in &cases {
        let runs: Vec<(f64, u64)> = (0..7).map(|_| frame(&session, arguments)).collect();
        let fastest = runs.iter().map(|run| run.0).fold(f64::INFINITY, f64::min);
        let slowest = runs.iter().map(|run| run.0).fold(0.0, f64::max);
        println!(
            "{name}: {fastest:.1} to {slowest:.1} ms ({} events shown)",
            runs[0].1
        );
    }

    // A moved gate: the tree is brought up to date, then the plot below it.
    let moved = json!({ "type": "polygon", "x": 0, "y": 1,
        "vertices": [[0.12 * x, 0.1 * y], [0.8 * x, 0.15 * y], [0.85 * x, 0.8 * y], [0.15 * x, 0.85 * y]] });
    let started = Instant::now();
    call(
        &session,
        "gates.edit",
        json!({ "sample": sample, "edits": [{ "id": outer, "gate": moved }] }),
    );
    let edit = started.elapsed().as_secs_f64() * 1e3;
    let started = Instant::now();
    call(&session, "gates.tree", json!({ "sample": sample }));
    let tree = started.elapsed().as_secs_f64() * 1e3;
    let (plot, _) = frame(
        &session,
        &json!({ "sample": sample, "x": 2, "y": 3, "population": outer }),
    );
    println!("after moving the outer gate: edit {edit:.1} ms, tree {tree:.1} ms, plot {plot:.1} ms");

    let _ = std::fs::remove_dir_all(&dir);
}
