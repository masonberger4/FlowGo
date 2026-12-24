//! The math behind a number, through the app's commands: every statistic
//! and every cell of a table opens to steps that give the number shown.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};

use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use serde_json::{Value, json};

fn call(session: &Session, command: &str, arguments: Value) -> Value {
    match dispatch(session, command, arguments) {
        Ok(Reply::Json(value)) => value,
        other => panic!("{command} gave {other:?}"),
    }
}

/// The public file again under another name, one bit of its last value
/// flipped so that it is another data set.
fn variant(dir: &Path, name: &str, bit: u8) -> PathBuf {
    let public = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../flowgo-fcs/tests/data/public/fortessa_fcs3.0_float_be.fcs");
    let mut bytes = fs::read(public).unwrap();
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

/// A workspace with two samples, each with Cells and Live inside it. Gives
/// the samples and the ids of the first one's populations.
fn workspace(name: &str) -> (Session, Vec<u64>, [u64; 2]) {
    let dir = std::env::temp_dir().join(format!("flowgo-math-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let s = Session::new(SessionConfig::under(dir.join("app")));
    call(&s, "workspace.create", json!({ "path": dir.join("w.flowgo") }));
    let paths = [variant(&dir, "one.fcs", 1), variant(&dir, "two.fcs", 2)];
    let added = call(&s, "samples.add", json!({ "paths": paths }));
    let samples: Vec<u64> = added["added"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect();
    let mut populations = Vec::new();
    for sample in &samples {
        let mut parent = Value::Null;
        for (name, top) in [("Cells", 150_000), ("Live", 90_000)] {
            let gate = json!({ "type": "polygon", "x": 0, "y": 1,
                "vertices": [[20_000, 0], [top, 0], [top, top], [20_000, top]] });
            let made = call(
                &s,
                "gates.add",
                json!({ "sample": sample, "name": name, "parent": parent, "gate": gate }),
            );
            parent = made["ids"][0].clone();
            populations.push(parent.as_u64().unwrap());
        }
    }
    (s, samples, [populations[0], populations[1]])
}

const OF_A_PARAMETER: [&str; 11] = [
    "mean",
    "geometric_mean",
    "median",
    "percentile",
    "mode",
    "sd",
    "cv",
    "robust_sd",
    "robust_cv",
    "mad",
    "mad_percent",
];

#[test]
fn every_statistic_opens_to_its_math() {
    let (s, samples, [cells, live]) = workspace("statistics");
    let mut requests: Vec<Value> = ["count", "freq_parent", "freq_grandparent", "freq_total"]
        .iter()
        .map(|stat| json!({ "population": live, "stat": stat }))
        .collect();
    requests.push(json!({ "population": live, "stat": "freq_of", "of": cells }));
    for stat in OF_A_PARAMETER {
        // A scatter on a linear scale and a stain on a biexponential one.
        for parameter in [0, 8] {
            requests.push(
                json!({ "population": live, "stat": stat, "parameter": parameter, "percentile": 90.0 }),
            );
        }
    }
    let answers = call(
        &s,
        "stats.compute",
        json!({ "sample": samples[0], "requests": requests }),
    );
    for (request, value) in requests.iter().zip(answers["values"].as_array().unwrap()) {
        let mut arguments = request.clone();
        arguments["sample"] = samples[0].into();
        let math = call(&s, "math.stat", arguments);
        let result: f64 = math["result"].as_str().unwrap().parse().unwrap();
        assert_eq!(result, value.as_f64().unwrap(), "{request}");
        // The last step gives the result, and every step says something.
        let steps = math["steps"].as_array().unwrap();
        assert_eq!(steps.last().unwrap()["result"], math["result"], "{request}");
        assert!(!math["formula"].as_str().unwrap().is_empty(), "{request}");
        assert_eq!(math["place"], "Cells / Live · one.fcs");
        // What can be opened gives the value it stands beside.
        for input in math["inputs"].as_array().unwrap() {
            if input["open"].is_null() {
                continue;
            }
            let opened = call(
                &s,
                input["open"]["command"].as_str().unwrap(),
                input["open"]["args"].clone(),
            );
            assert_eq!(opened["result"], input["value"], "{request}: {}", input["name"]);
        }
    }
    // Nothing is above all events, and the reply says so.
    let math = call(
        &s,
        "math.stat",
        json!({ "sample": samples[0], "stat": "freq_parent" }),
    );
    assert_eq!(math["result"], Value::Null);
    assert_eq!(math["notes"].as_array().unwrap().len(), 1);
}

#[test]
fn every_cell_of_a_table_opens_to_its_math() {
    let (s, samples, _) = workspace("tables");
    let made = call(
        &s,
        "tables.create",
        json!({ "columns": [
            { "kind": "statistic", "path": ["Cells"], "stat": "freq_parent" },
            { "kind": "statistic", "path": ["Cells", "Live"], "stat": "count", "rename": "Live", "hidden": true },
            { "kind": "keyword", "name": "$FIL" },
            { "kind": "statistic", "path": [], "stat": "median", "parameter": "FSC-A" },
            { "kind": "formula", "formula": "<Cell column=\"Live\"/> / <Cell column=\"Live\"[1]/> * 100", "rename": "Of first" },
            { "kind": "formula", "formula": "<Cell column=\"Of first\"/> - 1", "rename": "Less" }
        ] }),
    );
    let id = made["ids"][0].as_u64().unwrap();
    let preview = call(&s, "tables.preview", json!({ "id": id }));
    let visible = [0, 2, 3, 4, 5];
    for (row, label) in ["one.fcs", "two.fcs", "Mean", "SD"].iter().enumerate() {
        assert_eq!(preview["rows"][row]["label"], *label);
        for (at, column) in visible.iter().enumerate() {
            if *column == 2 {
                continue;
            }
            let mut arguments = json!({ "id": id, "column": column });
            match row {
                0 | 1 => arguments["sample"] = samples[row].into(),
                2 => arguments["summary"] = "mean".into(),
                _ => arguments["summary"] = "sd".into(),
            }
            let math = call(&s, "math.table", arguments);
            let cell = preview["rows"][row]["cells"][at].as_str().unwrap();
            let last = &math["steps"].as_array().unwrap().last().unwrap()["result"];
            assert_eq!(last, cell, "{label}, column {column}");
        }
    }

    // A formula names the row it read, and its inputs open.
    let math = call(
        &s,
        "math.table",
        json!({ "id": id, "column": 4, "sample": samples[1] }),
    );
    assert_eq!(math["title"], "Of first");
    assert_eq!(math["inputs"][0]["name"], "Live");
    assert_eq!(math["inputs"][1]["name"], "Live, row 1 (one.fcs)");
    let open = &math["inputs"][1]["open"];
    let opened = call(&s, open["command"].as_str().unwrap(), open["args"].clone());
    assert_eq!(opened["result"], math["inputs"][1]["value"]);

    // A keyword is not calculated, and a cell needs a row that exists.
    for bad in [
        json!({ "id": id, "column": 2, "sample": samples[0] }),
        json!({ "id": id, "column": 0 }),
        json!({ "id": id, "column": 0, "sample": 999 }),
        json!({ "id": id, "column": 99, "sample": samples[0] }),
    ] {
        let error = dispatch(&s, "math.table", bad).unwrap_err();
        assert!(error.message.ends_with('.'), "{}", error.message);
    }
}
