//! The qFACS screen's commands on copies of the public FCS file.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};

use flowgo_app::assistant::call_tool;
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

    an_agent_gets_the_same_numbers(&s, &run, &dir, beads);
    // The agent's runs leave the screen's run, and its math, alone.
    assert_eq!(call(&s, "math.qfacs", of_well.clone())["result"], math["result"]);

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

/// The calls of the skill flowgo-qfacs on the plate above, whose screen run is `run`. The
/// workspace is left as it was.
fn an_agent_gets_the_same_numbers(s: &Session, run: &Value, dir: &Path, beads: u64) {
    let ask = |name: &str, arguments: Value| {
        let outcome = call_tool(s, "mcp", name, arguments);
        assert!(!outcome.error, "{name}: {}", outcome.text);
        serde_json::from_str::<Value>(&outcome.text).unwrap()
    };
    let refused = |name: &str, arguments: Value| {
        let outcome = call_tool(s, "mcp", name, arguments);
        assert!(outcome.error, "{name}: {}", outcome.text);
        outcome.text
    };
    assert!(refused("qfacs_results", json!({})).contains("run_qfacs"));

    let ready = ask("check_qfacs", json!({}));
    assert_eq!(ready["ready"], json!(true), "{ready}");
    assert_eq!(ready["beads"][0]["sample"], json!(beads));
    assert_eq!(ready["plates"][0]["wells_in_layout"], json!(4));
    assert_eq!(ready["plates"][0]["wells_found"], json!(4));
    assert_eq!(ready["plates"][0]["samples_not_in_layout"], json!(1));

    // What stands in the way is said, with the names there are, and put right.
    let wrong = ask(
        "choose_qfacs_samples",
        json!({ "live_gate": "Alive", "pe_parameter": "nothing", "beads": [{ "gates": ["1", "2", "3", "4"] }] }),
    );
    assert_eq!(wrong["ready"], json!(false));
    let said = wrong["to_fix"].to_string();
    assert!(said.contains("have no single population Alive"), "{said}");
    assert!(said.contains("have no parameter nothing"), "{said}");
    assert!(said.contains("no sample has all four bead gates"), "{said}");
    assert_eq!(wrong["bead_samples_there_may_be"][0]["sample"], json!(beads));
    assert!(
        wrong["bead_samples_there_may_be"][0]["populations"]
            .to_string()
            .contains("Med Low")
    );
    assert_eq!(wrong["populations_there_are"]["paths"], json!(["Live"]));
    assert!(
        !wrong["parameters_there_are"]["parameters"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let none = json!({ "plates": [{ "name_contains": "no such file" }] });
    assert!(refused("choose_qfacs_samples", none).contains("No sample matches"));
    let unknown = json!({ "plates": [{ "plate_id": "P9", "name_contains": "one" }] });
    assert!(refused("choose_qfacs_samples", unknown).contains("P1"));
    call(s, "history.undo", json!({}));
    // With two plates in the setup FlowGo no longer takes every sample for the one.
    let mut two = call(s, "qfacs.get", json!({}))["config"].clone();
    let plates = two["setup"]["plates"].as_array_mut().unwrap();
    plates.push(json!({ "plate_id": "P2", "bead_run": "S1" }));
    call(s, "qfacs.set", json!({ "config": two }));
    let lost = ask("check_qfacs", json!({}));
    assert_eq!(lost["ready"], json!(false));
    let keywords = lost["plate_keywords_there_are"].as_array().unwrap();
    assert_eq!(
        keywords
            .iter()
            .map(|k| k["samples"].as_u64().unwrap())
            .sum::<u64>(),
        6
    );
    call(s, "history.undo", json!({}));
    // A plate picked by name: only the wells whose files match.
    let one = ask(
        "choose_qfacs_samples",
        json!({ "plates": [{ "name_contains": "one" }] }),
    );
    assert_eq!(one["plates"][0]["wells_found"], json!(1));
    assert_eq!(
        one["plates"][0]["wells_without_sample"],
        json!(["A02", "A03", "A12"])
    );
    call(s, "history.undo", json!({}));

    // The run's numbers are the screen's, to four figures.
    let near = |short: &Value, full: &Value| match (short.as_f64(), full.as_f64()) {
        (Some(a), Some(b)) => assert!((a - b).abs() <= 6e-4 * b.abs(), "{a} {b}"),
        (a, b) => assert_eq!(a, b),
    };
    let reply = ask("run_qfacs", json!({}));
    assert_eq!(reply["calculated"], json!(true));
    near(&reply["beads"][0]["slope"], &run["results"]["beads"][0]["slope"]);
    let fits = run["results"]["fits"].as_array().unwrap();
    assert_eq!(reply["fits"]["total"], json!(fits.len()));
    near(&reply["fits"]["rows"][0][4], &fits[0]["antigens"]);
    let page = ask("qfacs_results", json!({ "show": "wells", "limit": 3 }));
    assert_eq!(page["next_offset"], json!(3));
    let full = run["results"]["wells"].as_array().unwrap();
    for (row, well) in page["rows"].as_array().unwrap().iter().zip(full) {
        assert_eq!(row[1], well["well"]["well"]);
        near(&row[6], &well["gmfi"]);
        near(&row[9], &well["abc"]);
    }
    let antibody = ask("qfacs_results", json!({ "show": "wells", "reagent": "ab" }));
    assert_eq!(antibody["total"], json!(3));
    let math = json!({ "of": "well", "number": "abc", "plate": "P1", "well": "A01" });
    let shown: f64 = ask("show_qfacs_math", math)["result"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(Some(shown), full[0]["abc"].as_f64());
    let vague = refused("show_qfacs_math", json!({ "of": "fit", "number": "kd" }));
    assert!(vague.contains("cell_line"), "{vague}");

    // The workbook, written over only after a yes, also when the name has no extension.
    assert!(refused("export_qfacs", json!({ "path": dir.join("agent.csv") })).contains(".xlsx"));
    let to = json!({ "path": dir.join("agent") });
    let written = ask("export_qfacs", to.clone());
    assert_eq!(written["same_numbers_as_last_run"], json!(true));
    assert!(written["path"].as_str().unwrap().ends_with("agent.xlsx"));
    assert!(refused("export_qfacs", to).contains("Held back"));

    // A workbook takes the place of the setup, and what it lacks is said.
    let blank = ask("qfacs_blank_workbook", json!({ "path": dir.join("empty.xlsx") }));
    let empty = ask("import_qfacs_setup", json!({ "path": blank["path"] }));
    assert_eq!((&empty["done"], &empty["ready"]), (&json!(true), &json!(false)));
    call(s, "history.undo", json!({}));
    assert_eq!(ask("check_qfacs", json!({}))["ready"], json!(true));
}

/// Writes a made-up tube of FSC-A, SSC-A and PE-A: for each kind of bead how many and how
/// bright, and a little debris.
fn write_tube(path: &Path, kinds: &[(usize, f64)]) {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut uniform = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as f64 / (1u64 << 53) as f64
    };
    // The mean of twelve is near enough to a normal.
    let mut normal = || (0..12).map(|_| uniform()).sum::<f64>() - 6.0;
    let mut data: Vec<f32> = Vec::new();
    for &(events, bright) in kinds {
        for event in 0..events {
            let (size, glow) = if event % 10 == 0 {
                (4_000.0, 0.0)
            } else {
                (90_000.0, bright)
            };
            data.push((size * (1.0 + 0.04 * normal())) as f32);
            data.push((0.8 * size * (1.0 + 0.05 * normal())) as f32);
            data.push((glow * (1.0 + 0.1 * normal()) + 40.0 * normal()) as f32);
        }
    }
    let length = data.len() * 4;
    let start = 1024;
    let mut text = format!(
        "|$BEGINANALYSIS|0|$ENDANALYSIS|0|$BEGINSTEXT|0|$ENDSTEXT|0|$BEGINDATA|{start}|$ENDDATA|{}|\
         $BYTEORD|1,2,3,4|$DATATYPE|F|$MODE|L|$NEXTDATA|0|$PAR|3|$TOT|{}|$CYT|Test cytometer|",
        start + length - 1,
        data.len() / 3
    );
    for (at, name) in ["FSC-A", "SSC-A", "PE-A"].iter().enumerate() {
        let n = at + 1;
        text.push_str(&format!("$P{n}B|32|$P{n}E|0,0|$P{n}N|{name}|$P{n}R|262144|"));
    }
    let mut bytes = format!(
        "FCS3.1    {:>8}{:>8}{:>8}{:>8}{:>8}{:>8}",
        58,
        58 + text.len() - 1,
        start,
        start + length - 1,
        0,
        0
    )
    .into_bytes();
    bytes.extend_from_slice(text.as_bytes());
    bytes.resize(start, b' ');
    for value in data {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    fs::write(path, bytes).unwrap();
}

/// The four bead gates are placed by one step, the setup uses them, and what is no bead tube
/// is refused with the reason.
#[test]
fn the_bead_peaks_are_gated_or_refused() {
    let dir = std::env::temp_dir().join(format!("flowgo-qfacs-beads-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let lot = [474.0, 5359.0, 23843.0, 62336.0];
    let kinds = |counts: [usize; 4]| -> Vec<(usize, f64)> {
        counts.into_iter().zip(lot).map(|(n, pe)| (n, 1.5 * pe)).collect()
    };
    let paths = ["Beads.fcs", "three.fcs", "uneven.fcs"].map(|name| dir.join(name));
    write_tube(&paths[0], &kinds([2000; 4]));
    write_tube(&paths[1], &kinds([2000, 2000, 2000, 0]));
    write_tube(&paths[2], &kinds([2000, 2000, 800, 2000]));
    let s = Session::new(SessionConfig::under(dir.join("app")));
    call(&s, "workspace.create", json!({ "path": dir.join("w.flowgo") }));
    let added = call(&s, "samples.add", json!({ "paths": paths }));
    let ids: Vec<u64> = serde_json::from_value(added["added"].clone()).unwrap();
    let ask = |name: &str, arguments: Value| {
        let outcome = call_tool(&s, "mcp", name, arguments);
        (outcome.error, outcome.text)
    };
    let good = |name: &str, arguments: Value| {
        let (error, text) = ask(name, arguments);
        assert!(!error, "{name}: {text}");
        serde_json::from_str::<Value>(&text).unwrap()
    };
    let names = |sample: u64| -> Vec<String> {
        call(&s, "gates.tree", json!({ "sample": sample }))["populations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["name"].as_str().unwrap().to_owned())
            .collect()
    };

    // Without a setup the parameter has to be named.
    assert!(ask("gate_bead_peaks", json!({})).1.contains("PE parameter"));
    let setup = json!({
        "experiment": { "experiment_id": "T1", "pe_parameter": "PE-A", "live_gate": "Live" },
        "beads": [{ "bead_run": "S1", "kit_lot": "L", "pe": lot }],
    });
    call(&s, "qfacs.set", json!({ "config": { "setup": setup } }));
    assert!(
        good("check_qfacs", json!({}))["to_fix"]
            .to_string()
            .contains("gate_bead_peaks")
    );

    // The sample is found by its name, and the setup then uses it.
    let done = good("gate_bead_peaks", json!({}));
    assert_eq!(done["sample"], json!(ids[0]));
    assert_eq!(done["to_check"], json!([]), "{done}");
    assert_eq!(done["bead_line"]["check"], json!("PASS"));
    assert_eq!(done["inside"]["population"], json!("Beads"));
    for (gate, pe) in done["gates"].as_array().unwrap().iter().zip(lot) {
        assert!(
            (gate["gmfi"].as_f64().unwrap() / (1.5 * pe) - 1.0).abs() < 0.05,
            "{gate}"
        );
        assert!(gate["events"].as_u64().unwrap() > 1_700, "{gate}");
    }
    assert_eq!(names(ids[0]), ["Beads", "Low", "Med Low", "Med High", "High"]);
    let source = &call(&s, "qfacs.get", json!({}))["config"]["beads"][0];
    assert_eq!(source["sample"], json!(ids[0]));
    let checked = good("check_qfacs", json!({}));
    assert!(!checked["to_fix"].to_string().contains("Bead run"), "{checked}");

    // Each gate opens to the rule that placed it, and keeps what the rule counted.
    let tree = call(&s, "gates.tree", json!({ "sample": ids[0] }));
    let outer = &tree["populations"][0];
    for (at, gate) in tree["populations"].as_array().unwrap().iter().enumerate() {
        let of = json!({ "sample": ids[0], "population": gate["id"] });
        let math = call(&s, "math.gate", of);
        let notes = math["notes"].to_string();
        assert!(!notes.contains("changed"), "{notes}");
        if at > 0 {
            assert_eq!(gate["parent"], outer["id"]);
            assert!(
                math["formula"]
                    .as_str()
                    .unwrap()
                    .contains(&format!("peak {at} of the 4"))
            );
            assert_eq!(math["result"], json!(done["gates"][at - 1]["events"].to_string()));
        }
    }
    // Gates that are there stay, and one undo takes the step back.
    assert!(
        ask("gate_bead_peaks", json!({}))
            .1
            .contains("already has a population named Low")
    );
    call(&s, "history.undo", json!({}));
    assert!(names(ids[0]).is_empty());
    let source = &call(&s, "qfacs.get", json!({}))["config"]["beads"][0];
    assert_eq!(source["sample"], json!(null));

    // Three peaks are not four: nothing is placed.
    let (error, why) = ask("gate_bead_peaks", json!({ "sample": ids[1] }));
    assert!(
        error && why.contains("not sure") && why.contains("there are 3"),
        "{why}"
    );
    assert!(names(ids[1]).is_empty());
    // An odd peak is gated and marked, and the mark is told again by the check.
    let odd = good("gate_bead_peaks", json!({ "sample": ids[2] }));
    assert!(
        odd["to_check"][0].as_str().unwrap().starts_with("Med High has"),
        "{odd}"
    );
    let known = good("check_qfacs", json!({}))["to_know"].to_string();
    assert!(
        known.contains("the automatic gate Med High is worth a look"),
        "{known}"
    );
    call(&s, "workspace.close", json!({}));
}
