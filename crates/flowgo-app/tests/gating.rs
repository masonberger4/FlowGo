//! Gates, scales, plots and statistics through the interface's commands,
//! on the public FCS files, checked against the gating engine run directly
//! on the same events.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use flowgo_app::{GateSpec, Reply, ScaleSpec, Session, SessionConfig, dispatch};
use flowgo_fcs::FcsFile;
use flowgo_gate::{Columns, Gate, GatingTree, PopulationId, Scales, StatRequest, Statistic};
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
        "flowgo-gating-{name}-{}-{}",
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

/// Every parameter of the sample, in memory.
fn columns() -> Vec<Vec<f64>> {
    let file = FcsFile::open(fixture(SAMPLE)).unwrap();
    (0..file.parameters().len())
        .map(|index| file.read_column(index).unwrap())
        .collect()
}

/// The value below which `share` of a column lies.
fn quantile(column: &[f64], share: f64) -> f64 {
    let mut sorted = column.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted[((sorted.len() - 1) as f64 * share) as usize]
}

/// The positions of the first parameter shown linear and the first two
/// shown biexponential.
fn parameters(session: &Session, sample: u64) -> (usize, usize, usize) {
    let rows = call(session, "scales.list", json!({ "sample": sample }));
    let of = |kind: &str| -> Vec<usize> {
        rows.as_array()
            .unwrap()
            .iter()
            .filter(|row| row["scale"]["type"] == kind && row["name"] != "Time")
            .map(|row| row["index"].as_u64().unwrap() as usize)
            .collect()
    };
    let (linear, biex) = (of("linear"), of("biex"));
    (linear[0], biex[0], biex[1])
}

/// The counts the gating engine gives for the tree the interface lists,
/// with the scales the interface lists as stored.
fn engine_counts(session: &Session, sample: u64) -> HashMap<u64, u64> {
    let mut scales = Scales::new();
    for row in call(session, "scales.list", json!({ "sample": sample }))
        .as_array()
        .unwrap()
    {
        if row["stored"] == true {
            let spec: ScaleSpec = serde_json::from_value(row["scale"].clone()).unwrap();
            scales.set(row["index"].as_u64().unwrap() as usize, spec.scale().unwrap());
        }
    }
    let mut tree = GatingTree::new();
    let listed = call(session, "gates.tree", json!({ "sample": sample }));
    for row in listed["populations"].as_array().unwrap() {
        let spec: GateSpec = serde_json::from_value(row["gate"].clone()).unwrap();
        tree.add_gate(
            PopulationId(row["id"].as_u64().unwrap()),
            row["name"].as_str().unwrap(),
            row["parent"].as_u64().map(PopulationId),
            Gate::new(spec.shape().unwrap()),
        )
        .unwrap();
    }
    let mut events = Columns::new(columns()).unwrap();
    let evaluation = tree.evaluate(&scales, &mut events).unwrap();
    evaluation.counts().map(|(id, count)| (id.0, count)).collect()
}

/// The counts the interface lists, by population.
fn listed_counts(session: &Session, sample: u64) -> HashMap<u64, u64> {
    call(session, "gates.tree", json!({ "sample": sample }))["populations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (row["id"].as_u64().unwrap(), row["count"].as_u64().unwrap()))
        .collect()
}

/// A polygon around the middle of two parameters.
fn middle(data: &[Vec<f64>], x: usize, y: usize, low: f64, high: f64) -> Value {
    let (x0, x1) = (quantile(&data[x], low), quantile(&data[x], high));
    let (y0, y1) = (quantile(&data[y], low), quantile(&data[y], high));
    json!({ "type": "polygon", "x": x, "y": y, "vertices": [[x0, y0], [x1, y0], [x1, y1], [x0, y1]] })
}

#[test]
fn gates_are_drawn_changed_and_undone_with_the_engines_counts() {
    let (s, _dir, id) = workspace("gates");
    let data = columns();
    let events = data[0].len() as u64;
    let (linear, biex_x, biex_y) = parameters(&s, id);

    // Nothing is stored for a new sample.
    let empty = call(&s, "gates.tree", json!({ "sample": id }));
    assert_eq!(empty["events"], events);
    assert_eq!(empty["populations"], json!([]));

    // A polygon on a linear and a biexponential axis.
    let cells = call(
        &s,
        "gates.add",
        json!({ "sample": id, "name": " Cells ", "gate": middle(&data, linear, biex_x, 0.1, 0.9) }),
    );
    assert_eq!(cells["label"], "Add gate Cells on A01, fortessa_fcs3.0_float_be");
    assert_eq!(
        cells["state"]["undo"],
        "Add gate Cells on A01, fortessa_fcs3.0_float_be"
    );
    let cells = cells["ids"][0].as_u64().unwrap();

    // Its two axes are stored with it, and no other.
    let stored: Vec<u64> = call(&s, "scales.list", json!({ "sample": id }))
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["stored"] == true)
        .map(|row| row["index"].as_u64().unwrap())
        .collect();
    assert_eq!(stored, [linear as u64, biex_x as u64]);

    // One of each other kind below it.
    let x_low = quantile(&data[biex_x], 0.3);
    let x_high = quantile(&data[biex_x], 0.7);
    let y_mid = quantile(&data[biex_y], 0.5);
    // An ellipse is in grid units: 256 steps along each axis as drawn.
    let rows = call(&s, "scales.list", json!({ "sample": id }));
    let place = |index: usize, share: f64| {
        let spec: ScaleSpec = serde_json::from_value(rows[index]["scale"].clone()).unwrap();
        spec.scale().unwrap().position(quantile(&data[index], share)) * 256.0
    };
    let (left, right, centre) = (place(linear, 0.3), place(linear, 0.7), place(biex_x, 0.5));
    let below = [
        json!({ "type": "rectangle", "x": biex_x, "y": biex_y,
            "x_range": { "min": x_high, "max": x_low }, "y_range": { "min": y_mid } }),
        json!({ "type": "range", "x": biex_y, "range": { "min": y_mid, "max": quantile(&data[biex_y], 0.9) } }),
        json!({ "type": "ellipse", "x": linear, "y": biex_x,
            "foci": [[left, centre], [right, centre]], "distance": (right - left) * 1.2 }),
    ];
    let mut made = vec![cells];
    for (index, gate) in below.iter().enumerate() {
        let report = call(
            &s,
            "gates.add",
            json!({ "sample": id, "name": format!("Gate {index}"), "parent": cells, "gate": gate }),
        );
        made.push(report["ids"][0].as_u64().unwrap());
    }
    let quadrants = call(
        &s,
        "gates.add",
        json!({ "sample": id, "parent": cells, "gate": { "type": "quadrant", "x": biex_x, "y": biex_y, "split": [x_low, y_mid] } }),
    );
    assert_eq!(
        quadrants["label"],
        "Add quadrant gates on A01, fortessa_fcs3.0_float_be"
    );
    let quadrants: Vec<u64> = quadrants["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect();
    assert_eq!(quadrants.len(), 4);

    let tree = call(&s, "gates.tree", json!({ "sample": id }));
    let rows = tree["populations"].as_array().unwrap();
    assert_eq!(rows.len(), 8);
    let kinds: Vec<&str> = rows.iter().map(|row| row["kind"].as_str().unwrap()).collect();
    assert_eq!(
        kinds,
        [
            "polygon",
            "rectangle",
            "range",
            "ellipse",
            "rectangle",
            "rectangle",
            "rectangle",
            "rectangle"
        ]
    );
    assert!(rows[4]["name"].as_str().unwrap().starts_with("Q1: "));
    assert!(rows.iter().all(|row| row.get("problem").is_none()));

    // The counts are the engine's own.
    let listed = listed_counts(&s, id);
    assert_eq!(listed, engine_counts(&s, id));
    let in_cells = listed[&cells];
    assert!(in_cells > 0 && in_cells < events);
    assert!(
        made[1..]
            .iter()
            .all(|gate| listed[gate] > 0 && listed[gate] < in_cells),
        "{listed:?}"
    );
    // Every event of the parent is in exactly one quadrant.
    assert_eq!(quadrants.iter().map(|q| listed[q]).sum::<u64>(), in_cells);
    let first = &rows[0];
    assert!((first["of_parent"].as_f64().unwrap() - in_cells as f64 / events as f64 * 100.0).abs() < 1e-9);
    let child = &rows[1];
    assert!(
        (child["of_parent"].as_f64().unwrap() - listed[&made[1]] as f64 / in_cells as f64 * 100.0).abs()
            < 1e-9
    );
    assert!(
        (child["of_total"].as_f64().unwrap() - listed[&made[1]] as f64 / events as f64 * 100.0).abs() < 1e-9
    );

    // Moving the first gate changes it and everything below it.
    let moved = call(
        &s,
        "gates.edit",
        json!({ "sample": id, "edits": [{ "id": cells, "gate": middle(&data, linear, biex_x, 0.3, 0.7) }] }),
    );
    assert_eq!(
        moved["label"],
        "Change gate Cells on A01, fortessa_fcs3.0_float_be"
    );
    let after = listed_counts(&s, id);
    assert!(after[&cells] < in_cells);
    assert_eq!(after, engine_counts(&s, id));

    // Undo and redo.
    assert_eq!(
        call(&s, "history.undo", Value::Null)["label"],
        "Change gate Cells on A01, fortessa_fcs3.0_float_be"
    );
    assert_eq!(listed_counts(&s, id), listed);
    call(&s, "history.redo", Value::Null);
    assert_eq!(listed_counts(&s, id), after);

    // The split point of the quadrants moves as one step.
    let split = [quantile(&data[biex_x], 0.5), quantile(&data[biex_y], 0.4)];
    let sides = [
        (
            json!({ "max": split[0], "max_inclusive": false }),
            json!({ "min": split[1] }),
        ),
        (json!({ "min": split[0] }), json!({ "min": split[1] })),
        (
            json!({ "min": split[0] }),
            json!({ "max": split[1], "max_inclusive": false }),
        ),
        (
            json!({ "max": split[0], "max_inclusive": false }),
            json!({ "max": split[1], "max_inclusive": false }),
        ),
    ];
    let edits: Vec<Value> = quadrants
        .iter()
        .zip(&sides)
        .map(|(q, (x_range, y_range))| {
            json!({ "id": q, "gate": { "type": "rectangle", "x": biex_x, "y": biex_y, "x_range": x_range, "y_range": y_range } })
        })
        .collect();
    let steps = call(&s, "history.list", Value::Null).as_array().unwrap().len();
    let report = call(
        &s,
        "gates.edit",
        json!({ "sample": id, "edits": edits, "nudge": true }),
    );
    assert_eq!(report["label"], "Change 4 gates on A01, fortessa_fcs3.0_float_be");
    // Nudges that follow one another are one step, and one that changes
    // nothing is none.
    let again = call(
        &s,
        "gates.edit",
        json!({ "sample": id, "edits": edits[..3], "nudge": true }),
    );
    assert_eq!(again["done"], false);
    for share in [0.26, 0.27] {
        let gate = middle(&data, linear, biex_x, share, 0.75);
        call(
            &s,
            "gates.edit",
            json!({ "sample": id, "edits": [{ "id": cells, "gate": gate }], "nudge": true }),
        );
    }
    assert_eq!(
        call(&s, "history.list", Value::Null).as_array().unwrap().len(),
        steps + 2
    );
    call(&s, "history.undo", Value::Null);
    let nudged = listed_counts(&s, id);
    assert_eq!(nudged, engine_counts(&s, id));
    assert_eq!(quadrants.iter().map(|q| nudged[q]).sum::<u64>(), nudged[&cells]);

    // Renaming, and removing a gate with what is gated from it.
    call(
        &s,
        "gates.rename",
        json!({ "sample": id, "id": made[1], "name": "Bright" }),
    );
    let renamed = call(&s, "gates.tree", json!({ "sample": id }));
    assert_eq!(renamed["populations"][1]["name"], "Bright");
    let removed = call(
        &s,
        "gates.remove",
        json!({ "sample": id, "ids": [made[2], cells, 999_999] }),
    );
    assert_eq!(removed["done"], true);
    assert_eq!(
        call(&s, "gates.tree", json!({ "sample": id }))["populations"],
        json!([])
    );
    call(&s, "history.undo", Value::Null);
    assert_eq!(listed_counts(&s, id), nudged);
    assert_eq!(
        call(&s, "gates.remove", json!({ "sample": id, "ids": [999_999] }))["done"],
        false
    );

    // What cannot be done says so and changes nothing.
    let polygon = middle(&data, linear, biex_x, 0.2, 0.8);
    assert_eq!(
        code(
            &s,
            "gates.add",
            json!({ "sample": id, "name": "  ", "gate": polygon })
        ),
        "invalid"
    );
    assert_eq!(
        code(&s, "gates.add", json!({ "sample": id, "gate": polygon })),
        "invalid"
    );
    assert_eq!(
        code(
            &s,
            "gates.add",
            json!({ "sample": id, "name": "X", "gate": { "type": "range", "x": 999, "range": { "min": 1.0 } } })
        ),
        "invalid"
    );
    assert_eq!(
        code(
            &s,
            "gates.add",
            json!({ "sample": id + 50, "name": "X", "gate": polygon })
        ),
        "not_found"
    );
    assert_eq!(
        code(
            &s,
            "gates.edit",
            json!({ "sample": id, "edits": [{ "id": 999_999, "gate": polygon }] })
        ),
        "not_found"
    );
    assert_eq!(
        code(
            &s,
            "gates.rename",
            json!({ "sample": id, "id": cells, "name": "" })
        ),
        "invalid"
    );
    assert_eq!(listed_counts(&s, id), nudged);
}

#[test]
fn a_bisector_splits_a_histogram_or_a_plot_into_two_halves() {
    let (s, _dir, id) = workspace("bisector");
    let data = columns();
    let events = data[0].len() as u64;
    let (linear, biex_x, biex_y) = parameters(&s, id);
    let split = quantile(&data[biex_x], 0.4);

    // On a histogram: two range gates, the low side first.
    let report = call(
        &s,
        "gates.add",
        json!({ "sample": id, "gate": { "type": "bisector", "x": biex_x, "split": split } }),
    );
    assert_eq!(
        report["label"],
        "Add bisector gates on A01, fortessa_fcs3.0_float_be"
    );
    assert_eq!(report["ids"].as_array().unwrap().len(), 2);
    // On a plot of two parameters, split across its y axis: two rectangles
    // open along the other parameter.
    let across = quantile(&data[biex_y], 0.6);
    call(
        &s,
        "gates.add",
        json!({ "sample": id, "gate": { "type": "bisector", "x": biex_y, "y": linear, "split": across } }),
    );

    let tree = call(&s, "gates.tree", json!({ "sample": id }));
    let rows = tree["populations"].as_array().unwrap();
    let kinds: Vec<&str> = rows.iter().map(|row| row["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["range", "range", "rectangle", "rectangle"]);
    assert!(rows[0]["name"].as_str().unwrap().ends_with('-'));
    assert!(rows[1]["name"].as_str().unwrap().ends_with('+'));
    assert_eq!(rows[0]["gate"]["range"]["min"], Value::Null);
    assert_eq!(rows[1]["gate"]["range"]["min"], json!(split));
    assert_eq!(
        rows[2]["gate"]["y_range"],
        json!({ "min": null, "max": null, "max_inclusive": true })
    );

    // Every event with a value is in exactly one half, and the counts are the engine's.
    let listed = listed_counts(&s, id);
    assert_eq!(listed, engine_counts(&s, id));
    let ids: Vec<u64> = rows.iter().map(|row| row["id"].as_u64().unwrap()).collect();
    assert_eq!(listed[&ids[0]] + listed[&ids[1]], events);
    assert_eq!(listed[&ids[2]] + listed[&ids[3]], events);
    assert!(listed[&ids[0]] > 0 && listed[&ids[1]] > 0);

    // A bisector is two gates: it cannot be changed as one.
    assert_eq!(
        code(
            &s,
            "gates.edit",
            json!({ "sample": id, "edits": [{ "id": ids[0], "gate": { "type": "bisector", "x": biex_x, "split": 1.0 } }] })
        ),
        "invalid"
    );
}

#[test]
fn a_frame_counts_the_events_of_its_population() {
    let (s, _dir, id) = workspace("frames");
    let data = columns();
    let events = data[0].len() as u64;
    let (linear, biex_x, biex_y) = parameters(&s, id);
    let cells = call(
        &s,
        "gates.add",
        json!({ "sample": id, "name": "Cells", "gate": middle(&data, linear, biex_x, 0.2, 0.8) }),
    )["ids"][0]
        .as_u64()
        .unwrap();
    let in_cells = listed_counts(&s, id)[&cells];

    // All events, on a linear and a biexponential axis.
    let (header, counts) = frame(&s, json!({ "sample": id, "x": linear, "y": biex_x, "bins": 64 }));
    assert_eq!(header["kind"], "grid");
    assert_eq!(header["bins"], json!([64, 64]));
    assert_eq!(header["events"], events);
    assert_eq!(header["shown"], events);
    assert_eq!(header["population"], Value::Null);
    assert_eq!(counts.len(), 64 * 64);
    assert_eq!(counts.iter().map(|c| u64::from(*c)).sum::<u64>(), events);
    assert_eq!(header["peak"], *counts.iter().max().unwrap());
    let (x, y) = (&header["x"], &header["y"]);
    assert_eq!(
        (x["index"].as_u64(), y["index"].as_u64()),
        (Some(linear as u64), Some(biex_x as u64))
    );
    assert_eq!(
        (x["scale"]["type"].as_str(), y["scale"]["type"].as_str()),
        (Some("linear"), Some("biex"))
    );
    assert_eq!(
        (x["stored"].as_bool(), x["curve"].as_array().unwrap().len()),
        (Some(true), 2)
    );
    assert_eq!(y["curve"].as_array().unwrap().len(), 1025);
    assert!(
        y["ticks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tick| tick["label"] == "0")
    );

    // Each event is in the bin of its place on the axes.
    let spec: ScaleSpec = serde_json::from_value(y["scale"].clone()).unwrap();
    let scale = spec.scale().unwrap();
    let top = x["max"].as_f64().unwrap();
    let mut expected = vec![0u32; 64 * 64];
    for (xv, yv) in data[linear].iter().zip(&data[biex_x]) {
        let column = ((xv / top * 64.0) as usize).min(63);
        let row = ((scale.position(*yv) * 64.0).max(0.0) as usize).min(63);
        expected[row * 64 + column] += 1;
    }
    let differing: u64 = counts
        .iter()
        .zip(&expected)
        .map(|(a, b)| u64::from(a.abs_diff(*b)))
        .sum();
    // A value on the edge of a bin may fall either side of it.
    assert!(
        differing <= events / 500,
        "{differing} of {events} events are in another bin"
    );

    // The population, at the default size, and as a histogram.
    let (header, counts) = frame(
        &s,
        json!({ "sample": id, "x": biex_x, "y": biex_y, "population": cells }),
    );
    assert_eq!(header["bins"], json!([512, 512]));
    assert_eq!(header["shown"], in_cells);
    assert_eq!(header["events"], events);
    assert_eq!(header["y"]["stored"], false);
    assert_eq!(counts.iter().map(|c| u64::from(*c)).sum::<u64>(), in_cells);
    let (header, counts) = frame(&s, json!({ "sample": id, "x": biex_y, "population": cells }));
    assert_eq!(header["kind"], "histogram");
    assert_eq!(header["bins"], json!([256]));
    assert!(header.get("y").is_none());
    assert_eq!(counts.len(), 256);
    assert_eq!(counts.iter().map(|c| u64::from(*c)).sum::<u64>(), in_cells);
    // The same parameter on both axes is a diagonal.
    let (_, counts) = frame(&s, json!({ "sample": id, "x": linear, "y": linear, "bins": 32 }));
    assert_eq!(
        counts.iter().step_by(33).map(|c| u64::from(*c)).sum::<u64>(),
        events
    );

    assert_eq!(
        code(&s, "plot.frame", json!({ "sample": id, "x": 0, "y": 999 })),
        "invalid"
    );
    assert_eq!(
        code(
            &s,
            "plot.frame",
            json!({ "sample": id, "x": 0, "y": 1, "bins": 4 })
        ),
        "invalid"
    );
    assert_eq!(
        code(
            &s,
            "plot.frame",
            json!({ "sample": id, "x": 0, "y": 1, "bins": 5_000 })
        ),
        "invalid"
    );
    assert_eq!(
        code(&s, "plot.frame", json!({ "sample": id + 100, "x": 0, "y": 1 })),
        "not_found"
    );
    assert_eq!(
        code(
            &s,
            "plot.frame",
            json!({ "sample": id, "x": 0, "y": 1, "population": 999_999 })
        ),
        "not_found"
    );
}

#[test]
fn scales_are_set_on_one_sample_or_all_and_reset() {
    let (s, _dir, first) = workspace("scales");
    let second = call(
        &s,
        "samples.add",
        json!({ "paths": [fixture("cytek_xp5_fcs3.0_int24.fcs")] }),
    );
    let second = second["added"][0].as_u64().unwrap();
    let data = columns();
    let (linear, biex_x, _) = parameters(&s, first);
    let scale_of =
        |sample: u64, index: usize| call(&s, "scales.list", json!({ "sample": sample }))[index].clone();
    let name = scale_of(first, linear)["name"].as_str().unwrap().to_owned();
    let default = scale_of(first, linear)["scale"].clone();

    // On one sample.
    let log = json!({ "type": "log", "offset": 10.0, "decades": 4.0 });
    let report = call(
        &s,
        "scales.set",
        json!({ "sample": first, "parameter": linear, "scale": log }),
    );
    assert_eq!(report["done"], true);
    assert_eq!(scale_of(first, linear)["scale"], log);
    assert_eq!(scale_of(first, linear)["stored"], true);
    let (header, _) = frame(&s, json!({ "sample": first, "x": linear, "bins": 32 }));
    assert_eq!(header["x"]["scale"], log);
    let labels: Vec<&str> = header["x"]["ticks"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|tick| tick["label"].as_str())
        .collect();
    assert_eq!(labels, ["10", "100", "1K", "10K", "100K"]);

    // Back to the default: nothing is gated on it, so nothing stays stored.
    call(&s, "scales.set", json!({ "sample": first, "parameter": linear }));
    assert_eq!(scale_of(first, linear)["stored"], false);
    assert_eq!(scale_of(first, linear)["scale"], default);

    // With a gate on it, the default is stored instead, so the gate keeps
    // an axis to count on.
    let gate = middle(&data, linear, biex_x, 0.2, 0.8);
    let cells = call(
        &s,
        "gates.add",
        json!({ "sample": first, "name": "Cells", "gate": gate }),
    )["ids"][0]
        .as_u64()
        .unwrap();
    let before = listed_counts(&s, first)[&cells];
    let wide = json!({ "type": "linear", "min": 0.0, "max": 1_000_000.0 });
    call(
        &s,
        "scales.set",
        json!({ "sample": first, "parameter": linear, "scale": wide }),
    );
    assert_eq!(listed_counts(&s, first), engine_counts(&s, first));
    call(&s, "scales.set", json!({ "sample": first, "parameter": linear }));
    assert_eq!(scale_of(first, linear)["stored"], true);
    assert_eq!(scale_of(first, linear)["scale"], default);
    assert_eq!(listed_counts(&s, first)[&cells], before);

    // On every sample that has the parameter, as one step.
    let shares = call(&s, "scales.list", json!({ "sample": second }))
        .as_array()
        .unwrap()
        .iter()
        .position(|row| row["name"] == name.as_str());
    let report = call(
        &s,
        "scales.set",
        json!({ "sample": first, "parameter": linear, "scale": wide, "all": true }),
    );
    assert_eq!(report["done"], true);
    assert_eq!(scale_of(first, linear)["scale"], wide);
    if let Some(index) = shares {
        assert_eq!(scale_of(second, index)["scale"], wide);
    }
    call(&s, "history.undo", Value::Null);
    assert_eq!(scale_of(first, linear)["scale"], default);
    if let Some(index) = shares {
        assert_eq!(scale_of(second, index)["stored"], false);
    }

    assert_eq!(
        code(
            &s,
            "scales.set",
            json!({ "sample": first, "parameter": linear, "scale": { "type": "linear", "min": 5.0, "max": 5.0 } })
        ),
        "invalid"
    );
    assert_eq!(
        code(&s, "scales.set", json!({ "sample": first, "parameter": 999 })),
        "invalid"
    );
}

#[test]
fn a_scale_is_fitted_to_the_events_it_shows() {
    let (s, _dir, sample) = workspace("fit");
    let data = columns();
    let (linear, biex_x, biex_y) = parameters(&s, sample);
    let listed = |index: usize| call(&s, "scales.list", json!({ "sample": sample }))[index].clone();
    // A parameter whose every value is above zero: side scatter.
    let positive = (0..data.len())
        .find(|index| listed(*index)["name"] == "SSC-A")
        .unwrap();
    assert!(data[positive].iter().all(|value| *value > 0.0));
    // The share of a column's values that an axis holds between its ends.
    let held = |header: &Value, column: &[f64]| {
        let (min, max) = (
            header["x"]["min"].as_f64().unwrap(),
            header["x"]["max"].as_f64().unwrap(),
        );
        column.iter().filter(|v| (min..=max).contains(*v)).count() as f64 / column.len() as f64
    };

    for (parameter, kind) in [
        (linear, "linear"),
        (biex_x, "biex"),
        (positive, "log"),
        (biex_x, "linear"),
        (linear, "biex"),
    ] {
        let before = listed(parameter);
        let fitted = call(
            &s,
            "scales.fit",
            json!({ "sample": sample, "parameter": parameter, "type": kind }),
        );
        assert_eq!(fitted["type"], kind);
        // Fitting stores nothing: the answer is set like any other scale.
        assert_eq!(listed(parameter), before);
        let spec: ScaleSpec = serde_json::from_value(fitted.clone()).unwrap();
        spec.scale().unwrap();

        call(
            &s,
            "scales.set",
            json!({ "sample": sample, "parameter": parameter, "scale": fitted }),
        );
        assert_eq!(listed(parameter)["scale"], fitted);
        let (header, counts) = frame(&s, json!({ "sample": sample, "x": parameter, "bins": 64 }));
        let column = &data[parameter];
        if kind == "log" {
            // A log axis holds the events above zero in whole decades,
            // and not more decades than they need.
            let above = column.iter().filter(|v| **v > 0.0).count() as f64 / column.len() as f64;
            assert!(
                held(&header, column) >= 0.98 * above,
                "{fitted} holds {}",
                held(&header, column)
            );
            let decades = fitted["decades"].as_f64().unwrap();
            assert!(decades.fract() == 0.0 && decades <= 4.0, "{fitted}");
        } else {
            assert!(
                held(&header, column) >= 0.997,
                "{kind} {fitted} holds {}",
                held(&header, column)
            );
            // The events use the axis: the outer tenths are not all empty.
            let used = counts.iter().rposition(|count| *count > 0).unwrap()
                - counts.iter().position(|count| *count > 0).unwrap();
            assert!(used >= 48, "{kind} {fitted} uses {used} of 64 bins");
        }
        call(&s, "history.undo", Value::Null);
        assert_eq!(listed(parameter), before);
    }

    // Fitted to a population, the axis is the population's.
    let gate = middle(&data, biex_x, biex_y, 0.4, 0.6);
    let few = call(
        &s,
        "gates.add",
        json!({ "sample": sample, "name": "Few", "gate": gate }),
    )["ids"][0]
        .as_u64()
        .unwrap();
    let fit = |population: Value| {
        call(
            &s,
            "scales.fit",
            json!({ "sample": sample, "parameter": biex_x, "type": "linear", "population": population }),
        )
    };
    let (all, inside) = (fit(Value::Null), fit(json!(few)));
    let span = |scale: &Value| scale["max"].as_f64().unwrap() - scale["min"].as_f64().unwrap();
    assert!(
        span(&inside) < span(&all) / 2.0,
        "{inside} inside, {all} for all events"
    );
    assert!(inside["max"].as_f64().unwrap() >= quantile(&data[biex_x], 0.6));

    for (arguments, expected) in [
        (
            json!({ "sample": sample, "parameter": 999, "type": "linear" }),
            "invalid",
        ),
        (
            json!({ "sample": sample, "parameter": linear, "type": "arcsinh" }),
            "invalid",
        ),
        (
            json!({ "sample": sample, "parameter": linear, "type": "linear", "population": 987_654 }),
            "not_found",
        ),
        (
            json!({ "sample": 987_654, "parameter": 0, "type": "linear" }),
            "not_found",
        ),
    ] {
        assert_eq!(code(&s, "scales.fit", arguments.clone()), expected, "{arguments}");
    }
}

#[test]
fn gates_are_copied_to_other_samples_and_kept_in_the_file() {
    let dir = scratch("copy");
    let s = Session::new(SessionConfig::under(dir.join("app")));
    let path = dir.join("w.flowgo");
    call(&s, "workspace.create", json!({ "path": path }));
    // A second sample with the same parameters: a copy of the file whose
    // last value differs in its last bit, which makes it another data set.
    let other = dir.join("again");
    fs::create_dir_all(&other).unwrap();
    let mut bytes = fs::read(fixture(SAMPLE)).unwrap();
    let data_end: usize = std::str::from_utf8(&bytes[34..42])
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    bytes[data_end] ^= 1;
    fs::write(other.join("copy.fcs"), bytes).unwrap();
    let report = call(
        &s,
        "samples.add",
        json!({ "paths": [fixture(SAMPLE), other.join("copy.fcs")] }),
    );
    let (first, second) = (
        report["added"][0].as_u64().unwrap(),
        report["added"][1].as_u64().unwrap(),
    );
    let data = columns();
    let (linear, biex_x, biex_y) = parameters(&s, first);

    let cells = call(
        &s,
        "gates.add",
        json!({ "sample": first, "name": "Cells", "gate": middle(&data, linear, biex_x, 0.2, 0.8) }),
    )["ids"][0]
        .as_u64()
        .unwrap();
    call(
        &s,
        "gates.add",
        json!({ "sample": first, "name": "Bright", "parent": cells,
            "gate": { "type": "range", "x": biex_y, "range": { "min": quantile(&data[biex_y], 0.5) } } }),
    );
    let report = call(&s, "gates.copy", json!({ "from": first }));
    assert_eq!(report["done"], true);

    let counts = |sample: u64| -> Vec<(String, u64)> {
        call(&s, "gates.tree", json!({ "sample": sample }))["populations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    row["name"].as_str().unwrap().to_owned(),
                    row["count"].as_u64().unwrap(),
                )
            })
            .collect()
    };
    // The same events and the same gates give the same counts.
    assert_eq!(counts(second), counts(first));
    assert_eq!(counts(second).len(), 2);

    // Statistics of a population, against the engine's.
    let listed = call(&s, "gates.tree", json!({ "sample": second }));
    let bright = listed["populations"][1]["id"].as_u64().unwrap();
    let reply = call(
        &s,
        "stats.compute",
        json!({ "sample": second, "requests": [
            { "stat": "count" },
            { "population": bright, "stat": "count" },
            { "population": bright, "stat": "freq_parent" },
            { "population": bright, "stat": "median", "parameter": biex_y },
            { "population": bright, "stat": "mean", "parameter": linear },
            { "population": bright, "stat": "geometric_mean", "parameter": biex_y },
            { "population": bright, "stat": "cv", "parameter": biex_x },
        ] }),
    );
    let values: Vec<f64> = reply["values"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    let in_bright = counts(second)[1].1;
    assert_eq!(values[0], data[0].len() as f64);
    assert_eq!(values[1], in_bright as f64);
    assert!((values[2] - in_bright as f64 / counts(second)[0].1 as f64 * 100.0).abs() < 1e-9);
    let mut inside: Vec<(f64, f64)> = Vec::new();
    {
        // The engine, directly, for the events of the population.
        let mut scales = Scales::new();
        for row in call(&s, "scales.list", json!({ "sample": second }))
            .as_array()
            .unwrap()
        {
            let spec: ScaleSpec = serde_json::from_value(row["scale"].clone()).unwrap();
            scales.set(row["index"].as_u64().unwrap() as usize, spec.scale().unwrap());
        }
        let mut tree = GatingTree::new();
        for row in listed["populations"].as_array().unwrap() {
            let spec: GateSpec = serde_json::from_value(row["gate"].clone()).unwrap();
            tree.add_gate(
                PopulationId(row["id"].as_u64().unwrap()),
                "x",
                row["parent"].as_u64().map(PopulationId),
                Gate::new(spec.shape().unwrap()),
            )
            .unwrap();
        }
        let mut events = Columns::new(data.clone()).unwrap();
        let evaluation = tree.evaluate(&scales, &mut events).unwrap();
        let mask = evaluation.mask(PopulationId(bright)).unwrap();
        inside.extend(
            mask.iter()
                .map(|event| (data[biex_y][event], data[linear][event])),
        );
        let requests = [
            StatRequest::of(PopulationId(bright), Statistic::Median(biex_y)),
            StatRequest::of(PopulationId(bright), Statistic::GeometricMean(biex_y)),
            StatRequest::of(PopulationId(bright), Statistic::Cv(biex_x)),
        ];
        let direct = evaluation
            .statistics(&tree, &scales, &mut events, &requests)
            .unwrap();
        assert_eq!(Some(values[3]), direct[0]);
        assert_eq!(Some(values[5]), direct[1]);
        assert_eq!(Some(values[6]), direct[2]);
    }
    let mean = inside.iter().map(|(_, v)| v).sum::<f64>() / inside.len() as f64;
    assert!(
        (values[4] - mean).abs() <= mean.abs() * 1e-9,
        "{} against {mean}",
        values[4]
    );

    assert_eq!(
        code(
            &s,
            "stats.compute",
            json!({ "sample": second, "requests": [{ "stat": "median", "parameter": 999 }] })
        ),
        "invalid"
    );

    // Everything is in the file: a new session finds it there.
    call(&s, "workspace.close", Value::Null);
    drop(s);
    let again = Session::new(SessionConfig::under(dir.join("app2")));
    call(&again, "workspace.open", json!({ "path": path }));
    let reopened = call(&again, "gates.tree", json!({ "sample": second }));
    assert_eq!(reopened.get("problem"), None, "{reopened}");
    assert!(reopened["populations"][0]["count"].is_u64(), "{reopened}");
    let reopened: Vec<(String, u64)> = reopened["populations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["name"].as_str().unwrap().to_owned(),
                row["count"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(reopened.len(), 2);
    assert_eq!(reopened[1].1, in_bright);

    // A sample whose file is gone keeps its gates, without counts.
    fs::remove_file(other.join("copy.fcs")).unwrap();
    let third = Session::new(SessionConfig::under(dir.join("app3")));
    call(&again, "workspace.close", Value::Null);
    call(&third, "workspace.open", json!({ "path": path }));
    let gone = call(&third, "gates.tree", json!({ "sample": second }));
    assert_eq!(gone["populations"].as_array().unwrap().len(), 2);
    assert_eq!(gone["populations"][0]["count"], Value::Null);
    assert!(gone["problem"].as_str().unwrap().contains("copy.fcs"));
}

#[test]
fn a_control_is_counted_in_the_gates_and_on_the_scales_of_the_sample() {
    let (s, dir, sample) = workspace("control");
    // The control is the same file with one bit changed, so it must count
    // as the sample does wherever the sample's gates and scales are used.
    let mut bytes = fs::read(fixture(SAMPLE)).unwrap();
    let data_end: usize = std::str::from_utf8(&bytes[34..42])
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    bytes[data_end] ^= 1;
    fs::write(dir.join("control.fcs"), bytes).unwrap();
    let report = call(&s, "samples.add", json!({ "paths": [dir.join("control.fcs")] }));
    let control = report["added"][0].as_u64().unwrap();
    let data = columns();
    let (linear, biex_x, biex_y) = parameters(&s, sample);
    let add = |of: u64, name: &str, parent: Option<u64>, gate: Value| {
        call(
            &s,
            "gates.add",
            json!({ "sample": of, "name": name, "parent": parent, "gate": gate }),
        )["ids"][0]
            .as_u64()
            .unwrap()
    };
    let cells = add(sample, "Cells", None, middle(&data, linear, biex_x, 0.2, 0.8));
    let bright = add(
        sample,
        "Bright",
        Some(cells),
        json!({ "type": "range", "x": biex_y, "range": { "min": quantile(&data[biex_y], 0.5) } }),
    );
    // The control has a gate of the same name in another place, and another
    // scale on the plot's axis. Neither is used.
    add(control, "Cells", None, middle(&data, linear, biex_x, 0.45, 0.55));
    let own_scale = json!({ "type": "linear", "min": 0.0, "max": 1000.0 });
    call(
        &s,
        "scales.set",
        json!({ "sample": control, "parameter": biex_y, "scale": own_scale }),
    );
    let before = listed_counts(&s, control);

    for y in [Some(biex_y), None] {
        let plot = json!({ "sample": sample, "x": biex_x, "y": y, "population": cells });
        let (front, counts) = frame(&s, plot.clone());
        let mut asked = plot;
        asked["control"] = control.into();
        let (behind, control_counts) = frame(&s, asked);
        assert_eq!(control_counts, counts);
        for part in ["sample", "population", "revision", "kind", "bins", "shown"] {
            assert_eq!(behind[part], front[part], "{part}");
        }
        for axis in ["x", "y"] {
            assert_eq!(behind[axis]["scale"], front[axis]["scale"]);
        }
        assert_eq!(behind["control"], control);
        assert!(front.get("control").is_none());
        let inside: HashMap<u64, u64> = behind["gates"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| (row["id"].as_u64().unwrap(), row["count"].as_u64().unwrap()))
            .collect();
        assert_eq!(inside, listed_counts(&s, sample));
        let share = inside[&bright] as f64 / inside[&cells] as f64 * 100.0;
        let row = behind["gates"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == bright);
        assert!((row.unwrap()["of_parent"].as_f64().unwrap() - share).abs() < 1e-9);
    }
    // The control's own gates and counts are as they were.
    assert_eq!(listed_counts(&s, control), before);

    assert_eq!(
        code(
            &s,
            "plot.frame",
            json!({ "sample": sample, "x": biex_x, "control": 999_999 })
        ),
        "not_found"
    );
}
