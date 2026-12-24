//! The qFACS screen's commands on copies of the public FCS file.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};

use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use serde_json::{Value, json};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../flowgo-fcs/tests/data/public/fortessa_fcs3.0_float_be.fcs")
}

fn scratch() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("flowgo-qfacs-app-{}", std::process::id()));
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

/// The public file under another name with one bit of its last value flipped; its well
/// keyword (A01) rewritten to `well`, or taken away.
fn variant(dir: &Path, name: &str, bit: u8, well: Option<&str>) -> PathBuf {
    let mut bytes = fs::read(fixture()).unwrap();
    let data_end: usize = std::str::from_utf8(&bytes[34..42])
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    bytes[data_end] ^= bit;
    let at = bytes.windows(7).position(|w| w == b"WELL ID").unwrap();
    match well {
        Some(well) => bytes[at + 8..at + 11].copy_from_slice(well.as_bytes()),
        None => bytes[at..at + 7].copy_from_slice(b"WELL XX"),
    }
    let path = dir.join(name);
    fs::write(&path, bytes).unwrap();
    path
}

fn stat(s: &Session, sample: u64, population: u64, stat: &str, parameter: Option<usize>) -> f64 {
    let mut request = json!({ "population": population, "stat": stat });
    if let Some(p) = parameter {
        request["parameter"] = json!(p);
    }
    call(
        s,
        "stats.compute",
        json!({ "sample": sample, "requests": [request] }),
    )["values"][0]
        .as_f64()
        .unwrap()
}

/// The blank setup workbook is written with no workspace open, and imports as an empty
/// setup whose only problems are what is not filled in yet.
#[test]
fn the_blank_setup_workbook_imports_as_an_empty_setup() {
    let dir = std::env::temp_dir().join(format!("flowgo-qfacs-blank-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let s = Session::new(SessionConfig::under(dir.join("app")));
    let reply = call(&s, "qfacs.template", json!({ "path": dir.join("setup") }));
    let path = reply["path"].as_str().unwrap().to_owned();
    assert!(path.ends_with("setup.xlsx"));

    call(&s, "workspace.create", json!({ "path": dir.join("w.flowgo") }));
    assert_eq!(call(&s, "qfacs.get", json!({}))["stored"], json!(false));
    let view = call(&s, "qfacs.import", json!({ "path": path }));
    assert_eq!(view["stored"], json!(true));
    assert_eq!(view["config"]["source"], json!("setup.xlsx"));
    assert_eq!(view["config"]["setup"]["layout"], json!([]));
    let issues = view["issues"].as_array().unwrap();
    assert!(!issues.is_empty());
    // No sheet or column is missing: every problem is about the setup's content.
    assert!(issues.iter().all(|i| {
        let message = i["message"].as_str().unwrap();
        !message.contains("missing") && !message.contains("not found")
    }));
    call(&s, "workspace.close", json!({}));
}

#[test]
fn a_run_measures_wells_and_beads_through_the_gates() {
    let dir = scratch();
    let s = Session::new(SessionConfig::under(dir.join("app")));
    call(&s, "workspace.create", json!({ "path": dir.join("w.flowgo") }));
    assert_eq!(call(&s, "qfacs.get", json!({}))["stored"], json!(false));
    let added = call(
        &s,
        "samples.add",
        json!({ "paths": [
            variant(&dir, "beads.fcs", 8, None),
            variant(&dir, "one.fcs", 1, Some("A01")),
            variant(&dir, "A02-two.fcs", 2, None),
            variant(&dir, "three.fcs", 4, Some("A03")),
            variant(&dir, "blank.fcs", 16, Some("A12")),
            variant(&dir, "other.fcs", 32, Some("B05")),
        ] }),
    );
    let ids: Vec<u64> = added["added"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect();
    let (beads, wells) = (ids[0], &ids[1..]);

    let scales = call(&s, "scales.list", json!({ "sample": ids[1] }));
    let pe = scales[1]["name"].as_str().unwrap().to_owned();
    let all_events = |sample: u64, p: f64| {
        call(
            &s,
            "stats.compute",
            json!({ "sample": sample, "requests": [{ "stat": "percentile", "parameter": 1, "percentile": p }] }),
        )["values"][0]
            .as_f64()
            .unwrap()
    };
    // Four bead gates on the PE parameter, one per quintile.
    let cuts: Vec<f64> = [10.0, 25.0, 35.0, 50.0, 60.0, 75.0, 85.0, 99.0]
        .iter()
        .map(|p| all_events(beads, *p))
        .collect();
    let mut bead_gates = Vec::new();
    for (k, name) in ["Low", "Med Low", "Med High", "High"].iter().enumerate() {
        let id = call(
            &s,
            "gates.add",
            json!({ "sample": beads, "name": name,
                    "gate": { "type": "range", "x": 1, "range": { "min": cuts[2 * k], "max": cuts[2 * k + 1] } } }),
        )["ids"][0]
            .as_u64()
            .unwrap();
        bead_gates.push(id);
    }
    // A live gate on every well sample.
    let threshold = call(
        &s,
        "stats.compute",
        json!({ "sample": wells[0], "requests": [{ "stat": "median", "parameter": 0 }] }),
    )["values"][0]
        .as_f64()
        .unwrap();
    let live = call(
        &s,
        "gates.add",
        json!({ "sample": wells[0], "name": "Live",
                "gate": { "type": "range", "x": 0, "range": { "min": threshold } } }),
    )["ids"][0]
        .as_u64()
        .unwrap();
    call(&s, "gates.copy", json!({ "from": wells[0], "to": &wells[1..] }));

    let setup = json!({
        "experiment": { "experiment_id": "T1", "pe_parameter": pe, "live_gate": "Live" },
        "beads": [{ "bead_run": "S1", "kit_lot": "L", "pe": [500.0, 5000.0, 20000.0, 80000.0] }],
        "reagents": [{ "name": "Ab", "target": "X", "is_isotype": false, "fp_ratio": 1.0 }],
        "cell_lines": [{ "cell_line": "Line" }],
        "plates": [{ "plate_id": "P1", "bead_run": "S1" }],
        "layout": [{ "plate_id": "P1", "row": "A", "cell_line": "Line", "reagent": "Ab",
                     "top_conc_ug_ml": 10.0, "dilution_factor": 2.0, "first_col": 1, "n_points": 3,
                     "blank_cols": [12] }],
    });
    let view = call(&s, "qfacs.set", json!({ "config": { "setup": setup } }));
    assert_eq!(view["stored"], json!(true));
    assert_eq!(view["done"], json!(true));
    // One entry per plate and bead run, with the template's bead gate names.
    assert_eq!(view["config"]["plates"][0]["plate_id"], json!("P1"));
    assert_eq!(
        view["config"]["beads"][0]["gates"],
        json!(["Low", "Med Low", "Med High", "High"])
    );
    assert!(view["populations"].as_array().unwrap().contains(&json!("Live")));
    assert!(view["parameters"].as_array().unwrap().contains(&json!(pe)));

    // The math is that of a run's numbers.
    let of_well = json!({ "of": "well", "plate": "P1", "well": "A01" });
    let early = dispatch(&s, "math.qfacs", of_well.clone()).unwrap_err();
    assert_eq!(early.message, "Run the qFACS analysis first.");

    let run = call(&s, "qfacs.run", json!({}));
    assert_eq!(run["bead_samples"]["S1"], json!("beads.fcs"));
    let got = run["measurements"]["beads"]["S1"].as_array().unwrap().clone();
    for (k, gate) in bead_gates.iter().enumerate() {
        assert_eq!(
            got[k].as_f64().unwrap(),
            stat(&s, beads, *gate, "geometric_mean", Some(1))
        );
    }
    // The four layout wells are measured; B05 is not in the layout.
    let measured = run["measurements"]["wells"].as_array().unwrap();
    let names: Vec<&str> = measured.iter().map(|w| w["well"].as_str().unwrap()).collect();
    assert_eq!(names, ["A01", "A02", "A03", "A12"]);
    // The first sample holds the gate itself; the others hold copies of it.
    assert_eq!(
        measured[0]["count"].as_f64().unwrap(),
        stat(&s, wells[0], live, "count", None)
    );
    assert_eq!(
        measured[0]["gmfi"].as_f64().unwrap(),
        stat(&s, wells[0], live, "geometric_mean", Some(1))
    );
    assert!(
        measured
            .iter()
            .all(|w| w["count"].as_f64().unwrap() > 0.0 && w["gmfi"].as_f64().unwrap() > 0.0)
    );
    let uses = run["samples"].as_array().unwrap();
    assert!(
        uses.iter()
            .any(|u| u["name"] == json!("other.fcs") && u["used"] == json!("not in the layout"))
    );
    assert_eq!(run["results"]["beads"][0]["bead_run"], json!("S1"));
    assert_eq!(run["results"]["wells"].as_array().unwrap().len(), 4);
    assert_eq!(run["problems"], json!([]));

    // Numbers open to their math, down to the geometric means.
    let math = call(&s, "math.qfacs", of_well.clone());
    let well = &run["results"]["wells"][0];
    let same = |math: &Value, value: &Value| {
        let result: f64 = math["result"].as_str().unwrap().parse().unwrap();
        assert_eq!(result, value.as_f64().unwrap());
    };
    same(&math, &well["abc"]);
    let opened = &math["inputs"][0]["open"];
    assert_eq!(opened["command"], json!("math.stat"));
    same(&call(&s, "math.stat", opened["args"].clone()), &well["gmfi"]);
    let bead = call(
        &s,
        "math.qfacs",
        json!({ "of": "bead", "bead_run": "S1", "number": "slope" }),
    );
    same(&bead, &run["results"]["beads"][0]["slope"]);
    for (k, row) in bead["tables"][0]["rows"].as_array().unwrap().iter().enumerate() {
        same(&call(&s, "math.stat", row["open"]["args"].clone()), &got[k]);
    }
    let fit =
        json!({ "of": "fit", "cell_line": "Line", "reagent": "Ab", "model": "NS", "number": "antigens" });
    let fit = call(&s, "math.qfacs", fit);
    assert!(
        fit["notes"]
            .to_string()
            .contains("needs at least 5 points and has 3")
    );
    assert!(!math["notes"].to_string().contains("has changed since"));
    assert!(
        dispatch(
            &s,
            "math.qfacs",
            json!({ "of": "bead", "bead_run": "S2", "number": "r2" })
        )
        .is_err()
    );

    let out = dir.join("results");
    let export = call(&s, "qfacs.export", json!({ "path": out }));
    assert!(export["path"].as_str().unwrap().ends_with("results.xlsx"));
    assert!(fs::metadata(dir.join("results.xlsx")).unwrap().len() > 1000);

    // Storing the setup is one step of undo.
    call(&s, "history.undo", json!({}));
    assert_eq!(call(&s, "qfacs.get", json!({}))["stored"], json!(false));
    // The math stays that of the run, and says that the workspace has moved on.
    let after = call(&s, "math.qfacs", of_well.clone());
    assert_eq!(after["result"], math["result"]);
    assert!(after["notes"][0].as_str().unwrap().contains("has changed since"));
    call(&s, "workspace.close", json!({}));
    assert!(dispatch(&s, "math.qfacs", of_well).is_err());
}
