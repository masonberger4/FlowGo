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

fn number(value: &Value) -> f64 {
    value.as_str().unwrap().parse().unwrap()
}

/// The numbers of one column of a table of the math, by its title.
fn column(math: &Value, title: &str, at: usize) -> Vec<f64> {
    let table = table(math, title);
    let rows = table["rows"].as_array().unwrap();
    rows.iter().map(|row| number(&row["cells"][at])).collect()
}

fn table<'a>(math: &'a Value, title: &str) -> &'a Value {
    let tables = math["tables"].as_array().unwrap();
    tables
        .iter()
        .find(|table| table["title"] == title)
        .unwrap_or_else(|| panic!("no table {title}"))
}

fn near(a: f64, b: f64) {
    assert!((a - b).abs() <= 1e-9 * b.abs().max(1.0), "{a} is not {b}");
}

/// Gives a sample a compensation matrix of three detectors, or a spectral
/// one of four with a row of autofluorescence. Its results are the
/// parameters from 11 on.
fn give_matrix(s: &Session, sample: u64, spectral: bool) {
    let matrix = if spectral {
        json!({
            "name": "Panel", "spectral": true,
            "detectors": ["FITC-A", "PerCP-Cy5-5-A", "AmCyan-A", "PE-Texas Red-A"],
            "outputs": [
                { "detector": "FITC-A", "label": "FITC", "name": "" },
                { "detector": "PE-Texas Red-A", "label": "AF 594", "name": "" },
                { "detector": "AmCyan-A", "label": "AF 1", "name": "" }
            ],
            "values": [1.0, 0.1, 0.2, 0.3, 0.02, 0.4, 0.0, 1.0, 0.6, 0.2, 1.0, 0.3]
        })
    } else {
        json!({
            "name": "Three", "spectral": false,
            "detectors": ["FITC-A", "PerCP-Cy5-5-A", "AmCyan-A"],
            "outputs": [
                { "detector": "FITC-A", "label": "FITC", "name": "" },
                { "detector": "PerCP-Cy5-5-A", "label": null, "name": "" },
                { "detector": "AmCyan-A", "label": null, "name": "" }
            ],
            "values": [1.0, 0.1, 0.02, 0.05, 1.0, 0.0, 0.2, 0.03, 1.0]
        })
    };
    let report = call(
        s,
        "comp.apply",
        json!({ "matrix": matrix, "samples": [sample], "setup": { "controls": [] } }),
    );
    assert_eq!(report["assigned"], json!([sample]));
}

#[test]
fn one_event_of_a_matrix_result_opens_to_its_math() {
    let (s, samples, [_, live]) = workspace("events");
    for spectral in [false, true] {
        give_matrix(&s, samples[0], spectral);
        for parameter in [11, 12, 13] {
            // Without an event it is the one at the median.
            let asked = json!({ "sample": samples[0], "population": live, "parameter": parameter });
            let math = call(&s, "math.event", asked);
            assert_eq!(math["place"], "Cells / Live · one.fcs");
            let steps = math["steps"].as_array().unwrap();
            assert_eq!(steps.last().unwrap()["result"], math["result"]);

            // Redone from the numbers shown: the parts add up to the sum.
            let detectors = "The detectors of this event";
            let (values, coefficients) = (column(&math, detectors, 2), column(&math, detectors, 3));
            let sum: f64 = values.iter().zip(&coefficients).map(|(v, c)| v * c).sum();
            assert_eq!(sum, number(&steps[0]["result"]));
            assert_eq!(f64::from(sum as f32), number(&math["result"]));
            // The solve: 1 for its own signature.
            let own = column(&math, detectors, 1);
            near(own.iter().zip(&coefficients).map(|(s, c)| s * c).sum(), 1.0);

            // Each row's amount is the sum its own math gives.
            let light = math["tables"]
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["title"].as_str().unwrap().starts_with("Where the light"))
                .unwrap();
            let mut opened = 0;
            for row in light["rows"].as_array().unwrap() {
                if row["open"].is_null() {
                    assert_eq!(row["cells"][1], steps[0]["result"]);
                    continue;
                }
                let other = call(&s, "math.event", row["open"]["args"].clone());
                assert_eq!(other["steps"][0]["result"], row["cells"][1]);
                assert_eq!(other["event"]["number"], math["event"]["number"]);
                opened += 1;
            }
            assert_eq!(opened, 2);

            let titles: Vec<&str> = math["tables"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t["title"].as_str().unwrap())
                .collect();
            assert_eq!(titles.contains(&"How close the fit comes"), spectral);
            // Alexa Fluor 594 is a stain; AF 1 is the cells' own light.
            let glow = spectral && parameter != 13;
            assert_eq!(titles.contains(&"Autofluorescence taken out"), glow);
            if glow {
                let totals = &table(&math, "Autofluorescence taken out")["totals"];
                near(number(&totals[2][3]), sum);
                assert!(number(&totals[1][3]) != 0.0);
            }
        }
    }
}

#[test]
fn statistics_of_a_matrix_result_open_to_an_event() {
    let (s, samples, [_, live]) = workspace("examples");
    give_matrix(&s, samples[0], true);
    for stat in OF_A_PARAMETER {
        let request = json!({ "sample": samples[0], "population": live, "stat": stat, "parameter": 11, "percentile": 33.0 });
        let math = call(&s, "math.stat", request.clone());
        let steps = math["steps"].as_array().unwrap();
        assert_eq!(steps.last().unwrap()["result"], math["result"], "{stat}");
        let events: Vec<&Value> = math["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|input| input["open"]["command"] == "math.event")
            .collect();
        let direct = !["robust_sd", "robust_cv", "mad", "mad_percent"].contains(&stat);
        assert_eq!(!events.is_empty(), direct, "{stat}");
        for input in events {
            let opened = call(&s, "math.event", input["open"]["args"].clone());
            assert_eq!(opened["result"], input["value"], "{stat}");
        }
        // A parameter of the file has no such math.
        let mut raw = request;
        raw["parameter"] = 6.into();
        let raw = call(&s, "math.stat", raw);
        assert!(!raw.to_string().contains("math.event"), "{stat}");
    }
}

#[test]
fn the_events_of_a_population_are_walked_through() {
    let (s, samples, [_, live]) = workspace("walk");
    give_matrix(&s, samples[0], false);
    let ask = |population: Value, event: Value| json!({ "sample": samples[0], "population": population, "parameter": 11, "event": event });
    let count = call(
        &s,
        "math.stat",
        json!({ "sample": samples[0], "population": live, "stat": "count" }),
    );
    // Back to the first, then forward to the last: every event once.
    let mut at = call(&s, "math.event", ask(json!(live), Value::Null));
    while let Some(previous) = at["event"]["previous"].as_u64() {
        at = call(&s, "math.event", ask(json!(live), json!(previous)));
    }
    let mut walked = 1;
    while let Some(next) = at["event"]["next"].as_u64() {
        at = call(&s, "math.event", ask(json!(live), json!(next)));
        assert!(!at.to_string().contains("This event is not in"));
        walked += 1;
    }
    assert_eq!(walked as f64, number(&count["result"]));

    // Over all the events every one is next to the one before.
    let all = call(&s, "math.event", ask(Value::Null, json!(1)));
    assert_eq!(
        all["event"],
        json!({ "number": 1, "of": 11_585, "previous": null, "next": 2 })
    );
    let last = call(&s, "math.event", ask(Value::Null, json!(11_585)));
    assert_eq!(last["event"]["next"], Value::Null);
    // An event outside the population is shown and said to be outside.
    let outside = (1..200)
        .map(|event| call(&s, "math.event", ask(json!(live), json!(event))))
        .find(|math| math.to_string().contains("This event is not in Live."));
    assert!(outside.is_some());

    for (parameter, event) in [(11, 0), (11, 11_586), (0, 1), (99, 1)] {
        let bad = json!({ "sample": samples[0], "parameter": parameter, "event": event });
        let error = dispatch(&s, "math.event", bad).unwrap_err();
        assert!(error.message.ends_with('.'), "{}", error.message);
    }
}

#[test]
fn a_rescaled_cytometer_has_a_step_for_it() {
    let (s, _, _) = workspace("rescaled");
    let dir = std::env::temp_dir().join(format!("flowgo-math-rescaled-{}", std::process::id()));
    let path = variant(&dir, "three.fcs", 4);
    let mut bytes = fs::read(&path).unwrap();
    let at = bytes.windows(5).position(|w| w == b"LSRII").unwrap();
    bytes[at..at + 5].copy_from_slice(b"YETI ");
    fs::write(&path, bytes).unwrap();
    let sample = call(&s, "samples.add", json!({ "paths": [path] }))["added"][0]
        .as_u64()
        .unwrap();
    give_matrix(&s, sample, false);
    let math = call(&s, "math.event", json!({ "sample": sample, "parameter": 12 }));
    let steps = math["steps"].as_array().unwrap();
    assert!(
        steps.last().unwrap()["math"]
            .as_str()
            .unwrap()
            .ends_with("÷ 10000")
    );
    assert_eq!(steps.last().unwrap()["result"], math["result"]);
    let median = call(
        &s,
        "math.stat",
        json!({ "sample": sample, "stat": "median", "parameter": 12 }),
    );
    assert_eq!(median["result"], math["result"]);
}

#[test]
fn one_event_of_a_derived_parameter_opens_to_its_math() {
    let (s, samples, [_, live]) = workspace("derived");
    give_matrix(&s, samples[0], false);
    for (name, formula) in [
        ("Ratio", "[Comp-FITC-A] / [FSC-A]"),
        ("Score", "log(abs([Ratio])) * 100 + -2 ^ 2"),
        ("Broken", "ln(0 * [FSC-A] - 1)"),
        ("Copy", "[FSC-A]"),
    ] {
        call(&s, "derived.put", json!({ "name": name, "formula": formula }));
    }
    let ask = |parameter: u64| {
        let asked = json!({ "sample": samples[0], "population": live, "parameter": parameter });
        call(&s, "math.event", asked)
    };
    // The parameters 0 to 10 are the file's, 11 to 13 the matrix's.
    for parameter in 14..18 {
        let math = ask(parameter);
        let steps = math["steps"].as_array().unwrap();
        assert_eq!(steps.last().unwrap()["result"], math["result"]);
        let median = call(
            &s,
            "math.stat",
            json!({ "sample": samples[0], "population": live, "stat": "median", "parameter": parameter }),
        );
        // The median opens to an event that has its value.
        let open = median["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|input| input["open"]["command"] == "math.event")
            .unwrap();
        let opened = call(&s, "math.event", open["open"]["args"].clone());
        assert_eq!(opened["result"], open["value"]);
    }

    let ratio = ask(14);
    assert!(ratio["title"].as_str().unwrap().starts_with("Ratio of event "));
    assert_eq!(ratio["formula"], "[Comp-FITC-A] / [FSC-A]");
    let inputs = ratio["inputs"].as_array().unwrap();
    let (stain, scatter) = (number(&inputs[0]["value"]), number(&inputs[1]["value"]));
    assert_eq!(number(&ratio["steps"][0]["result"]), stain / scatter);
    assert_eq!(f64::from((stain / scatter) as f32), number(&ratio["result"]));
    // The unmixed value opens to its own math; what the cytometer measured does not.
    let other = call(&s, "math.event", inputs[0]["open"]["args"].clone());
    assert_eq!(other["result"], inputs[0]["value"]);
    assert_eq!(other["event"], ratio["event"]);
    assert!(inputs[1]["open"].is_null());

    // A derived parameter made of another one, redone from the steps.
    let score = ask(15);
    let value = number(&score["inputs"][0]["value"]);
    let back = call(&s, "math.event", score["inputs"][0]["open"]["args"].clone());
    assert_eq!(back["result"], score["inputs"][0]["value"]);
    let steps = score["steps"].as_array().unwrap();
    let results: Vec<f64> = steps.iter().map(|step| number(&step["result"])).collect();
    let log = value.abs().log10();
    assert_eq!(results[..5], [value.abs(), log, log * 100.0, 4.0, -4.0]);
    assert_eq!(steps[4]["math"], "-(4)");
    assert_eq!(results[5], log * 100.0 + -4.0);
    assert!(score.to_string().contains("FlowGo reads the formula as"));

    let broken = ask(16);
    assert_eq!(broken["result"], "0");
    assert_eq!(broken["steps"][2]["result"], "not a number");
    assert!(broken.to_string().contains("no finite number"));
    let copy = ask(17);
    assert_eq!(copy["inputs"][0]["value"], copy["result"]);

    let scales = call(&s, "scales.list", json!({ "sample": samples[0] }));
    let calculated: Vec<u64> = scales
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["calculated"] == true)
        .map(|row| row["index"].as_u64().unwrap())
        .collect();
    assert_eq!(calculated, (11..18).collect::<Vec<u64>>());
}

#[test]
fn a_heat_map_well_opens_to_its_math() {
    let (s, samples, _) = workspace("heatmap");
    for (stat, parameter) in [("count", None), ("freq_parent", None), ("median", Some("FSC-A"))] {
        let of = json!({ "path": ["Cells", "Live"], "stat": stat, "parameter": parameter });
        let mut asked = of.clone();
        asked["samples"] = json!(samples);
        let map = call(&s, "plate.heatmap", asked);
        for (sample, cell) in samples.iter().zip(map["cells"].as_array().unwrap()) {
            let mut asked = of.clone();
            asked["sample"] = (*sample).into();
            let math = call(&s, "math.heatmap", asked);
            assert_eq!(number(&math["result"]), cell["value"].as_f64().unwrap(), "{stat}");
            let name = cell["name"].as_str().unwrap();
            assert_eq!(math["place"], format!("Cells / Live · {name}"));
        }
    }
    let missing = json!({ "sample": samples[0], "path": ["Dead"], "stat": "count" });
    assert_eq!(
        dispatch(&s, "math.heatmap", missing).unwrap_err().code,
        "not_found"
    );
}

#[test]
fn a_control_behind_a_plot_opens_to_its_math() {
    let (s, samples, [cells, live]) = workspace("control");
    // The control's own gate is another one, so that using it would show.
    let gate = json!({ "type": "polygon", "x": 0, "y": 1,
        "vertices": [[0, 0], [30_000, 0], [30_000, 30_000], [0, 30_000]] });
    let made = call(
        &s,
        "gates.add",
        json!({ "sample": samples[0], "name": "Low", "parent": live, "gate": gate }),
    );
    let low = made["ids"][0].as_u64().unwrap();
    let frame = s.plot_frame(
        &serde_json::from_value(json!({ "sample": samples[0], "x": 0, "y": 1, "control": samples[1] }))
            .unwrap(),
    );
    let gates = frame.unwrap().header["gates"].clone();
    for population in [cells, live, low] {
        let row = gates
            .as_array()
            .unwrap()
            .iter()
            .find(|gate| gate["id"] == population)
            .unwrap();
        let front = json!({ "sample": samples[0], "x": 0, "y": 1 });
        let math = call(
            &s,
            "math.stat",
            json!({ "sample": samples[1], "population": population, "stat": "freq_parent", "front": front }),
        );
        assert_eq!(number(&math["result"]), row["of_parent"].as_f64().unwrap());
        assert!(math["place"].as_str().unwrap().ends_with("two.fcs"));
        assert!(math["notes"].to_string().contains("in the gates of one.fcs"));
        // Its counts are those behind the plot too.
        let open = &math["inputs"][0]["open"];
        let opened = call(&s, "math.stat", open["args"].clone());
        assert_eq!(number(&opened["result"]), row["count"].as_f64().unwrap());
    }
}

#[test]
fn a_table_is_exported_with_its_math() {
    use calamine::{Data, Reader, Xlsx, open_workbook};

    let (s, samples, _) = workspace("export");
    let columns = json!([
        { "kind": "statistic", "path": ["Cells"], "stat": "freq_parent" },
        { "kind": "statistic", "path": ["Cells", "Live"], "stat": "count", "rename": "Live", "hidden": true },
        { "kind": "keyword", "name": "$FIL" },
        { "kind": "statistic", "path": [], "stat": "median", "parameter": "FSC-A" },
        { "kind": "statistic", "path": ["Dead"], "stat": "count" },
        { "kind": "formula", "formula": "<Cell column=\"Live\"/> * 2", "rename": "Twice" },
        { "kind": "formula", "formula": "<Cell column=\"Live\"/> / <Cell column=\"Live\"[1]/> * 100", "rename": "Of first" }
    ]);
    let folder = std::env::temp_dir().join(format!("flowgo-math-export-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    // With and without the formula that reads another row.
    for take in [7, 6] {
        let columns = &columns.as_array().unwrap()[..take];
        let made = call(
            &s,
            "tables.create",
            json!({ "name": format!("T{take}"), "columns": columns }),
        );
        let id = made["ids"][0].as_u64().unwrap();
        let path = folder.join("table.xlsx");
        let plain = folder.join("plain.xlsx");
        call(&s, "tables.export", json!({ "id": id, "path": plain }));
        let report = call(
            &s,
            "tables.export",
            json!({ "id": id, "path": path, "math": true }),
        );
        assert_eq!(report["rows"], 2);

        let mut book: Xlsx<_> = open_workbook(&path).unwrap();
        assert_eq!(book.sheet_names(), ["Sheet0", "Math"]);
        // The table is the one exported without the math.
        let table = book.worksheet_range("Sheet0").unwrap();
        let mut other: Xlsx<_> = open_workbook(&plain).unwrap();
        assert_eq!(table, other.worksheet_range("Sheet0").unwrap());

        let sheet = book.worksheet_range("Math").unwrap();
        let lines: Vec<&[Data]> = sheet.rows().collect();
        assert_eq!(lines[0][0], Data::String("Sample".into()));
        let results = |sample: &str, column: &str| -> Vec<Data> {
            lines
                .iter()
                .filter(|line| line[0] == *sample && line[1] == *column && line[2] == *"Result")
                .map(|line| line[5].clone())
                .collect()
        };
        // Every calculated number of the table has its result here, once.
        let rows: Vec<&[Data]> = table.rows().collect();
        for row in &rows[1..] {
            let name = row[0].to_string();
            for (at, header) in rows[0].iter().enumerate().skip(1) {
                let header = header.to_string();
                let explained = results(&name, &header);
                if header == "$FIL" {
                    assert!(explained.is_empty());
                } else if row[at] != Data::Empty {
                    assert_eq!(explained, [row[at].clone()], "{name}, {header}");
                }
            }
        }
        // A hidden column a formula reads is explained too, but has no Mean.
        assert_eq!(results("two.fcs", "Live (hidden)").len(), 1);
        assert!(results("Mean", "Live (hidden)").is_empty());
        // An empty cell says why.
        let why = lines
            .iter()
            .any(|line| line[0] == *"one.fcs" && line[2] == *"Note" && line[3].to_string().contains("Dead"));
        assert!(why);
        // Steps have what they were worked out from, and no step was lost.
        let of = |part: &str| lines.iter().filter(|line| line[2] == *part).count();
        assert!(of("Step") >= of("Result") - 2 && of("Input") > 0);
        assert_eq!(of("Formula"), of("Result"));
        // Windows does not delete a file that is open.
        drop((book, other));
        fs::remove_file(&path).unwrap();

        for bad in [
            json!({ "id": id, "path": folder.join("t.csv"), "math": true }),
            json!({ "id": id, "path": path, "math": true, "layout": "tableau" }),
        ] {
            assert_eq!(dispatch(&s, "tables.export", bad).unwrap_err().code, "invalid");
        }
        assert!(!path.exists());
    }
    fs::remove_dir_all(&folder).unwrap();
    assert_eq!(samples.len(), 2);
}
