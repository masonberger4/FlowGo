//! FlowJo workspaces through the app: finding the FCS files, importing as
//! one step of undo, and saving for FlowJo.
//!
//! The workspaces are written by `flowgo_wsp::write_new` from the public
//! FCS files of the reader's tests, so nothing here is anyone's data.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use flowgo_fcs::FcsFile;
use flowgo_wsp::{
    AxisTransform, Criterion, GateDef, GateDimension, GateShape, Group, NodeSpans, ParameterName,
    PopulationKind, PopulationNode, Sample, Span, TransformDef, Workspace, read_file, write_new,
};
use serde_json::{Value, json};

const FIRST: &str = "fortessa_fcs3.0_float_be.fcs";
const SECOND: &str = "cytek_xp5_fcs3.0_int24.fcs";

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../flowgo-fcs/tests/data/public")
        .join(name)
}

fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "flowgo-flowjo-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn session(dir: &Path) -> Session {
    Session::new(SessionConfig::under(dir.join("app")))
}

fn call(session: &Session, command: &str, arguments: Value) -> Value {
    match dispatch(session, command, arguments) {
        Ok(Reply::Json(value)) => value,
        Ok(Reply::Frame(_)) => panic!("{command} sent a frame"),
        Err(e) => panic!("{command} failed: {e}"),
    }
}

fn code(session: &Session, command: &str, arguments: Value) -> &'static str {
    match dispatch(session, command, arguments) {
        Ok(_) => panic!("{command} should have failed"),
        Err(e) => e.code,
    }
}

/// The value below which `share` of a parameter's events lie.
fn quantile(file: &FcsFile<std::fs::File>, parameter: usize, share: f64) -> f64 {
    let mut sorted = file.read_column(parameter).unwrap();
    sorted.sort_by(f64::total_cmp);
    sorted[((sorted.len() - 1) as f64 * share) as usize]
}

fn node(name: &str, parent: Option<usize>, kind: PopulationKind) -> PopulationNode {
    PopulationNode {
        name: name.into(),
        parent,
        kind,
        // FlowJo's count is not known here. The tests that compare counts
        // take FlowGo's.
        count: Some(1),
        attributes: Vec::new(),
        statistics: Vec::new(),
        span: Span::default(),
        spans: NodeSpans::default(),
    }
}

fn gate(shape: GateShape) -> PopulationKind {
    PopulationKind::Gate(GateDef {
        id: None,
        parent_id: None,
        shape,
        events_inside: true,
        resolution: Some(256),
        attributes: Vec::new(),
    })
}

/// A FlowJo sample for an FCS file, as if FlowJo had last seen the file on
/// another computer, with three populations: `Cells` (a polygon), and
/// below it `Low` (a range) and `Not low` (a NOT gate). Also the file's
/// keywords, which FlowJo copies into the workspace.
fn flowjo_sample(id: &str, path: &Path) -> (Sample, Vec<(String, String)>) {
    let file = FcsFile::open(path).unwrap();
    let parameters: Vec<ParameterName> = file
        .parameters()
        .iter()
        .map(|p| ParameterName {
            name: Arc::from(p.name.as_str()),
            label: Arc::from(""),
        })
        .collect();
    let transforms = file
        .parameters()
        .iter()
        .map(|p| AxisTransform {
            parameter: Arc::from(p.name.as_str()),
            transform: Arc::new(TransformDef {
                element: "transforms:linear".into(),
                attributes: vec![
                    ("transforms:minRange".into(), "0".into()),
                    ("transforms:maxRange".into(), format!("{}", p.range)),
                    ("gain".into(), "1".into()),
                ],
            }),
            span: Span::default(),
        })
        .collect();
    let x = parameters[0].name.to_string();
    let y = parameters[1].name.to_string();
    let (x0, x1) = (quantile(&file, 0, 0.1), quantile(&file, 0, 0.9));
    let (y0, y1) = (quantile(&file, 1, 0.1), quantile(&file, 1, 0.9));
    let populations = vec![
        node(
            "Cells",
            None,
            gate(GateShape::Polygon {
                x: x.clone(),
                y,
                vertices: vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]],
            }),
        ),
        node(
            "Low",
            Some(0),
            gate(GateShape::Rectangle {
                dimensions: vec![GateDimension {
                    parameter: x,
                    min: Some(x0),
                    max: Some(quantile(&file, 0, 0.5)),
                }],
            }),
        ),
        node("Not low", Some(0), PopulationKind::Not(vec!["Cells/Low".into()])),
    ];
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    let sample = Sample {
        id: id.into(),
        uri: format!("file:/C:/Users/someone/Plate%201/{name}"),
        name,
        file_parameter_count: parameters.len(),
        parameters: parameters.into(),
        transforms,
        event_count: Some(file.event_count()),
        populations,
        ..Sample::default()
    };
    let keywords = file
        .keywords()
        .iter()
        .filter_map(|k| Some((k.key.to_owned(), file.keyword(k.key).ok()??.into_owned())))
        .collect();
    (sample, keywords)
}

/// Writes a FlowJo workspace with a sample for each file.
fn flowjo_workspace(wsp: &Path, files: &[PathBuf]) {
    let mut workspace = Workspace::default();
    let mut keywords = BTreeMap::new();
    for (number, file) in files.iter().enumerate() {
        let (sample, copied) = flowjo_sample(&(number + 1).to_string(), file);
        keywords.insert(sample.id.clone(), copied);
        workspace.samples.push(sample);
    }
    let mut out = Vec::new();
    write_new(&workspace, |sample| keywords[&sample.id].clone(), &mut out).unwrap();
    fs::write(wsp, out).unwrap();
}

/// A folder with a FlowJo workspace and, in a folder below it, the two FCS
/// files it names.
fn plate(name: &str) -> (PathBuf, PathBuf) {
    let dir = scratch(name);
    let data = dir.join("fcs");
    fs::create_dir_all(&data).unwrap();
    for file in [FIRST, SECOND] {
        fs::copy(fixture(file), data.join(file)).unwrap();
    }
    let wsp = dir.join("Made up plate.wsp");
    flowjo_workspace(&wsp, &[data.join(FIRST), data.join(SECOND)]);
    (dir, wsp)
}

/// The populations of a sample by name, with FlowGo's counts.
fn counts(session: &Session, sample: u64) -> BTreeMap<String, u64> {
    call(session, "gates.tree", json!({ "sample": sample }))["populations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["name"].as_str().unwrap().to_owned(),
                row["count"]
                    .as_u64()
                    .unwrap_or_else(|| panic!("{row} has no count")),
            )
        })
        .collect()
}

fn population_id(session: &Session, sample: u64, name: &str) -> u64 {
    call(session, "gates.tree", json!({ "sample": sample }))["populations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == name)
        .unwrap_or_else(|| panic!("no population {name}"))["id"]
        .as_u64()
        .unwrap()
}

fn names(sample: &Sample) -> Vec<&str> {
    sample.populations.iter().map(|p| p.name.as_str()).collect()
}

#[test]
fn a_flowjo_workspace_is_inspected_without_changing_anything() {
    let (dir, wsp) = plate("inspect");
    let s = session(&dir);
    let preview = call(&s, "flowjo.inspect", json!({ "path": wsp }));
    assert_eq!(preview["name"], "Made up plate");
    assert_eq!(preview["found"], 2);
    assert_eq!(preview["missing"], 0);
    assert_eq!(preview["populations"], 6);
    assert_eq!(preview["left_out"], 0);
    let first = &preview["samples"][0];
    assert_eq!(first["name"], FIRST);
    // The file is not where FlowJo last saw it, and was found by what is in it.
    assert_eq!(first["link"], "found");
    assert!(first["file"].as_str().unwrap().ends_with(FIRST));
    let tree: Vec<(&str, u64, &str)> = first["populations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["name"].as_str().unwrap(),
                row["depth"].as_u64().unwrap(),
                row["kind"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        tree,
        [
            ("Cells", 0, "polygon"),
            ("Low", 1, "range"),
            ("Not low", 1, "not")
        ]
    );
    // A workspace to import into is offered next to the file.
    assert_eq!(
        preview["suggested"],
        dir.join("Made up plate.flowgo").display().to_string()
    );
    assert_eq!(call(&s, "workspace.state", Value::Null)["open"], false);
    assert_eq!(
        code(&s, "flowjo.inspect", json!({ "path": dir.join("nothing.wsp") })),
        "not_found"
    );
    fs::write(dir.join("not a workspace.wsp"), "hello").unwrap();
    assert_eq!(
        code(
            &s,
            "flowjo.inspect",
            json!({ "path": dir.join("not a workspace.wsp") })
        ),
        "flowjo"
    );
}

#[test]
fn files_elsewhere_are_missing_until_their_folder_is_named() {
    let dir = scratch("elsewhere");
    let far = scratch("elsewhere-data");
    // The file has another name there: it is known by its content.
    fs::copy(fixture(FIRST), far.join("renamed.fcs")).unwrap();
    let wsp = dir.join("w.wsp");
    flowjo_workspace(&wsp, &[fixture(FIRST)]);
    let s = session(&dir);

    let preview = call(&s, "flowjo.inspect", json!({ "path": wsp }));
    assert_eq!(preview["found"], 0);
    assert_eq!(preview["missing"], 1);
    assert_eq!(preview["samples"][0]["link"], "missing");

    let target = dir.join("w.flowgo");
    let report = call(&s, "flowjo.import", json!({ "path": wsp, "target": target }));
    assert_eq!(report["added"], json!([]));
    assert_eq!(report["skipped"][0]["path"], FIRST);
    assert_eq!(report["state"]["samples"], 0);

    let preview = call(&s, "flowjo.inspect", json!({ "path": wsp, "folders": [far] }));
    assert_eq!(preview["found"], 1);
    assert!(
        preview["samples"][0]["file"]
            .as_str()
            .unwrap()
            .ends_with("renamed.fcs")
    );
    let report = call(&s, "flowjo.import", json!({ "path": wsp, "folders": [far] }));
    assert_eq!(report["added"].as_array().unwrap().len(), 1);
    assert_eq!(report["populations"], 3);
}

#[test]
fn an_import_is_one_step_that_undo_takes_back() {
    let (dir, wsp) = plate("import");
    let s = session(&dir);
    // Without a target there must be an open workspace.
    assert_eq!(code(&s, "flowjo.import", json!({ "path": wsp })), "no_workspace");

    let target = dir.join("Made up plate.flowgo");
    let report = call(&s, "flowjo.import", json!({ "path": wsp, "target": target }));
    assert_eq!(report["workspace"], "Made up plate");
    assert_eq!(report["skipped"], json!([]));
    assert_eq!(report["populations"], 6);
    assert_eq!(report["left_out_total"], 0);
    assert_eq!(report["state"]["samples"], 2);
    assert_eq!(report["state"]["undo"], "Import FlowJo workspace Made up plate");
    let added: Vec<u64> = report["added"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect();
    assert_eq!(report["links"][0], json!({ "sample": added[0], "wsp": "1" }));

    // The gates evaluate, on FlowJo's axis scales.
    for sample in &added {
        let counts = counts(&s, *sample);
        assert_eq!(counts.len(), 3);
        assert!(counts["Cells"] > 0);
        assert!(counts["Low"] > 0 && counts["Low"] < counts["Cells"]);
        assert_eq!(counts["Low"] + counts["Not low"], counts["Cells"]);
        let stored = call(&s, "scales.list", json!({ "sample": sample }))
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["stored"] == true)
            .count();
        assert!(stored >= 2, "the axis scales of the workspace are stored");
    }

    // A file that is already in the workspace is not added twice.
    let again = call(&s, "flowjo.import", json!({ "path": wsp }));
    assert_eq!(again["added"], json!([]));
    assert_eq!(again["skipped"].as_array().unwrap().len(), 2);
    assert_eq!(again["state"]["samples"], 2);

    // A workspace is never replaced.
    assert_eq!(
        code(&s, "flowjo.import", json!({ "path": wsp, "target": target })),
        "exists"
    );

    let undone = call(&s, "history.undo", Value::Null);
    assert_eq!(undone["label"], "Import FlowJo workspace Made up plate");
    assert_eq!(undone["state"]["samples"], 0);
    assert_eq!(code(&s, "gates.tree", json!({ "sample": added[0] })), "not_found");
    let redone = call(&s, "history.redo", Value::Null);
    assert_eq!(redone["state"]["samples"], 2);
    assert_eq!(counts(&s, added[0]).len(), 3);
}

#[test]
fn an_unchanged_import_saves_as_the_file_flowjo_wrote() {
    let (dir, wsp) = plate("identical");
    let s = session(&dir);
    call(
        &s,
        "flowjo.import",
        json!({ "path": wsp, "target": dir.join("w.flowgo") }),
    );
    // The name gets its extension.
    let report = call(&s, "flowjo.save", json!({ "path": dir.join("copy") }));
    let saved = dir.join("copy.wsp");
    assert_eq!(report["path"], saved.display().to_string());
    assert_eq!(report["changed"], 0);
    assert_eq!(report["samples"], 2);
    assert_eq!(report["populations"], 6);
    assert_eq!(report["based_on"], wsp.display().to_string());
    assert_eq!(report["notes"], json!([]));
    assert_eq!(fs::read(&saved).unwrap(), fs::read(&wsp).unwrap());
    assert!(!dir.join("copy.wsp.part").exists());

    // The file that was imported is never written over.
    assert_eq!(code(&s, "flowjo.save", json!({ "path": wsp })), "exists");
}

#[test]
fn edits_made_in_flowgo_are_saved_for_flowjo() {
    let (dir, wsp) = plate("edits");
    let s = session(&dir);
    let report = call(
        &s,
        "flowjo.import",
        json!({ "path": wsp, "target": dir.join("w.flowgo") }),
    );
    let (first, second) = (
        report["added"][0].as_u64().unwrap(),
        report["added"][1].as_u64().unwrap(),
    );
    let cells = population_id(&s, first, "Cells");
    let median = quantile(&FcsFile::open(fixture(FIRST)).unwrap(), 0, 0.5);

    call(
        &s,
        "gates.rename",
        json!({ "sample": first, "id": population_id(&s, first, "Low"), "name": "Dim" }),
    );
    call(
        &s,
        "gates.remove",
        json!({ "sample": first, "ids": [population_id(&s, first, "Not low")] }),
    );
    call(
        &s,
        "gates.add",
        json!({ "sample": first, "name": "High", "parent": cells,
                "gate": { "type": "range", "x": 0, "range": { "min": median } } }),
    );
    let now = counts(&s, first);

    let report = call(&s, "flowjo.save", json!({ "path": dir.join("edited.wsp") }));
    assert_eq!(report["samples"], 2);
    assert_eq!(report["populations"], 6);
    assert!(report["changed"].as_u64().unwrap() > 0);
    assert_eq!(report["notes"], json!([]));

    let before = read_file(&wsp).unwrap();
    let after = read_file(dir.join("edited.wsp")).unwrap();
    let edited = &after.samples[0];
    assert_eq!(names(edited), ["Cells", "Dim", "High"]);
    assert_eq!(edited.populations[1].parent, Some(0));
    assert_eq!(edited.populations[2].parent, Some(0));
    // An untouched gate keeps what FlowJo stored, and what changed carries
    // FlowGo's count.
    assert_eq!(edited.populations[0], {
        let mut cells = before.samples[0].populations[0].clone();
        cells.span = edited.populations[0].span;
        cells.spans = edited.populations[0].spans;
        cells
    });
    assert_eq!(edited.populations[1].count, Some(now["Dim"]));
    assert_eq!(edited.populations[2].count, Some(now["High"]));
    match &edited.populations[2].kind {
        PopulationKind::Gate(GateDef {
            shape: GateShape::Rectangle { dimensions },
            ..
        }) => {
            assert_eq!(dimensions.len(), 1);
            assert_eq!(dimensions[0].min, Some(median));
            assert_eq!(dimensions[0].max, None);
        }
        other => panic!("High was written as {other:?}"),
    }
    // The other sample is as FlowJo wrote it.
    assert_eq!(names(&after.samples[1]), ["Cells", "Low", "Not low"]);
    assert_eq!(
        after.samples[1]
            .populations
            .iter()
            .map(|p| p.count)
            .collect::<Vec<_>>(),
        [Some(1), Some(1), Some(1)]
    );

    // A sample removed in FlowGo is not in the file.
    call(&s, "samples.remove", json!({ "ids": [second] }));
    let report = call(&s, "flowjo.save", json!({ "path": dir.join("one.wsp") }));
    assert_eq!(report["samples"], 1);
    assert_eq!(read_file(dir.join("one.wsp")).unwrap().samples[0].name, FIRST);

    // What FlowJo would read gives FlowGo the same tree again.
    let other = session(&dir.join("again"));
    let report = call(
        &other,
        "flowjo.import",
        json!({ "path": dir.join("edited.wsp"), "target": dir.join("again.flowgo") }),
    );
    assert_eq!(report["populations"], 6);
    assert_eq!(counts(&other, report["added"][0].as_u64().unwrap()), now);
}

#[test]
fn a_workspace_made_in_flowgo_is_written_whole() {
    let dir = scratch("whole");
    let s = session(&dir);
    assert_eq!(
        code(&s, "flowjo.save", json!({ "path": dir.join("w.wsp") })),
        "no_workspace"
    );
    call(&s, "workspace.create", json!({ "path": dir.join("w.flowgo") }));
    assert_eq!(
        code(&s, "flowjo.save", json!({ "path": dir.join("w.wsp") })),
        "invalid"
    );

    let added = call(&s, "samples.add", json!({ "paths": [fixture(FIRST)] }));
    let sample = added["added"][0].as_u64().unwrap();
    let file = FcsFile::open(fixture(FIRST)).unwrap();
    let (x0, x1) = (quantile(&file, 0, 0.2), quantile(&file, 0, 0.8));
    let (y0, y1) = (quantile(&file, 1, 0.2), quantile(&file, 1, 0.8));
    let cells = call(
        &s,
        "gates.add",
        json!({ "sample": sample, "name": "Cells",
                "gate": { "type": "polygon", "x": 0, "y": 1, "vertices": [[x0, y0], [x1, y0], [x1, y1], [x0, y1]] } }),
    )["ids"][0]
        .as_u64()
        .unwrap();
    call(
        &s,
        "gates.add",
        json!({ "sample": sample, "name": "Inner", "parent": cells,
                "gate": { "type": "rectangle", "x": 0, "y": 1,
                          "x_range": { "min": x0, "max": quantile(&file, 0, 0.5) }, "y_range": { "min": y0 } } }),
    );
    let now = counts(&s, sample);
    assert!(now["Inner"] > 0 && now["Inner"] < now["Cells"]);

    let report = call(&s, "flowjo.save", json!({ "path": dir.join("w.wsp") }));
    assert_eq!(report["based_on"], Value::Null);
    assert_eq!(report["samples"], 1);
    assert_eq!(report["populations"], 2);
    assert_eq!(report["notes"], json!([]));

    let written = read_file(dir.join("w.wsp")).unwrap();
    let saved = &written.samples[0];
    assert_eq!(saved.name, FIRST);
    assert_eq!(saved.event_count, Some(file.event_count()));
    assert_eq!(names(saved), ["Cells", "Inner"]);
    assert_eq!(saved.populations[0].count, Some(now["Cells"]));
    assert_eq!(saved.populations[1].count, Some(now["Inner"]));
    assert_eq!(saved.transforms.len(), file.parameters().len());
    assert_eq!(written.groups[0].name, "All Samples");

    // FlowGo reads its own file back to the same counts, and finds the FCS
    // file where the workspace says it is.
    let other = session(&dir.join("again"));
    let preview = call(&other, "flowjo.inspect", json!({ "path": dir.join("w.wsp") }));
    assert_eq!(preview["samples"][0]["link"], "recorded");
    let report = call(
        &other,
        "flowjo.import",
        json!({ "path": dir.join("w.wsp"), "target": dir.join("again.flowgo") }),
    );
    assert_eq!(counts(&other, report["added"][0].as_u64().unwrap()), now);
}

#[test]
fn a_flowjo_file_that_is_gone_means_the_workspace_is_written_whole() {
    let (dir, wsp) = plate("gone");
    let s = session(&dir);
    let report = call(
        &s,
        "flowjo.import",
        json!({ "path": wsp, "target": dir.join("w.flowgo") }),
    );
    let first = report["added"][0].as_u64().unwrap();
    let now = counts(&s, first);
    fs::remove_file(&wsp).unwrap();

    let report = call(&s, "flowjo.save", json!({ "path": dir.join("whole.wsp") }));
    assert_eq!(report["based_on"], Value::Null);
    assert_eq!(report["samples"], 2);
    assert_eq!(report["populations"], 6);
    assert!(report["notes"][0].as_str().unwrap().contains("written whole"));
    let written = read_file(dir.join("whole.wsp")).unwrap();
    assert_eq!(names(&written.samples[0]), ["Cells", "Low", "Not low"]);
    assert_eq!(written.samples[0].populations[2].count, Some(now["Not low"]));
    assert_eq!(
        written.samples[0].populations[2].kind,
        PopulationKind::Not(vec!["Cells/Low".into()])
    );
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect()
}

fn setting<'a>(group: &'a Group, key: &str) -> &'a str {
    group
        .settings
        .iter()
        .find(|(name, _)| name == key)
        .map_or("", |(_, value)| value.as_str())
}

/// A plate like [`plate`] whose workspace also has two groups: "Treated"
/// with the first sample put in by hand and a gate of its own, and
/// "Controls" with a rule and the second sample.
fn grouped_plate(name: &str) -> (PathBuf, PathBuf) {
    let dir = scratch(name);
    let data = dir.join("fcs");
    fs::create_dir_all(&data).unwrap();
    let mut workspace = Workspace::default();
    let mut keywords = BTreeMap::new();
    for (number, file) in [FIRST, SECOND].into_iter().enumerate() {
        fs::copy(fixture(file), data.join(file)).unwrap();
        let (sample, copied) = flowjo_sample(&(number + 1).to_string(), &data.join(file));
        keywords.insert(sample.id.clone(), copied);
        workspace.samples.push(sample);
    }
    workspace.groups.push(Group {
        name: "Treated".into(),
        settings: pairs(&[
            ("name", "Treated"),
            ("live", "1"),
            ("role", "ws.group.dlog.undefined"),
            ("key", ""),
            ("synchronized", "1"),
            ("foreground", "#0000D0"),
            ("fontStyle", "plain"),
        ]),
        sample_ids: vec!["1".into()],
        manually_included: vec!["1".into()],
        populations: vec![workspace.samples[0].populations[0].clone()],
        ..Group::default()
    });
    workspace.groups.push(Group {
        name: "Controls".into(),
        settings: pairs(&[
            ("name", "Controls"),
            ("live", "1"),
            ("role", "ws.group.dlog.compensation"),
            ("key", ""),
            ("synchronized", "0"),
            ("foreground", "#bc1900"),
            ("fontStyle", "bold"),
        ]),
        criteria: vec![Criterion {
            connector: "And".into(),
            keyword: "$FIL".into(),
            function: "Contains".into(),
            value: "cytek".into(),
        }],
        sample_ids: vec!["2".into()],
        ..Group::default()
    });
    let wsp = dir.join("Grouped plate.wsp");
    let mut out = Vec::new();
    write_new(&workspace, |sample| keywords[&sample.id].clone(), &mut out).unwrap();
    fs::write(&wsp, out).unwrap();
    (dir, wsp)
}

fn group_named<'a>(groups: &'a Value, name: &str) -> &'a Value {
    groups
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["name"] == name)
        .unwrap_or_else(|| panic!("no group {name}"))
}

#[test]
fn groups_come_in_with_a_flowjo_workspace_and_go_back_out() {
    let (dir, wsp) = grouped_plate("groups");
    let s = session(&dir);
    let report = call(
        &s,
        "flowjo.import",
        json!({ "path": wsp, "target": dir.join("w.flowgo") }),
    );
    assert_eq!(report["groups"], 2);
    let sample_of = |wsp_id: &str| {
        report["links"]
            .as_array()
            .unwrap()
            .iter()
            .find(|link| link["wsp"] == wsp_id)
            .unwrap()["sample"]
            .as_u64()
            .unwrap()
    };
    let (first, second) = (sample_of("1"), sample_of("2"));

    // "All Samples" is FlowJo's own; the two others are FlowGo groups now.
    let groups = call(&s, "groups.list", json!({}));
    assert_eq!(groups.as_array().unwrap().len(), 2);
    let treated = group_named(&groups, "Treated");
    assert_eq!(treated["members"], json!([first]));
    assert_eq!(treated["gates"], 1);
    assert_eq!(treated["colour"], "#0000d0");
    assert_eq!(treated["synchronized"], true);
    let controls = group_named(&groups, "Controls");
    assert_eq!(controls["members"], json!([second]));
    assert_eq!(controls["criteria"][0]["keyword"], "$FIL");
    assert_eq!(controls["criteria"][0]["test"], "contains");
    let (treated, controls) = (treated["id"].as_u64().unwrap(), controls["id"].as_u64().unwrap());

    // Untouched groups go back exactly as FlowJo wrote them.
    call(&s, "flowjo.save", json!({ "path": dir.join("same.wsp") }));
    assert_eq!(fs::read(dir.join("same.wsp")).unwrap(), fs::read(&wsp).unwrap());

    call(
        &s,
        "groups.add_samples",
        json!({ "group": treated, "samples": [second] }),
    );
    call(
        &s,
        "groups.update",
        json!({ "group": controls, "name": "Reference" }),
    );
    call(
        &s,
        "groups.create",
        json!({ "name": "Made here", "live": false, "samples": [first], "colour": "#00aa00" }),
    );
    let saved = call(&s, "flowjo.save", json!({ "path": dir.join("edited.wsp") }));
    assert_eq!(saved["notes"], json!([]));
    let back = read_file(dir.join("edited.wsp")).unwrap();
    let names: Vec<&str> = back.groups.iter().map(|group| group.name.as_str()).collect();
    assert_eq!(names, ["All Samples", "Treated", "Reference", "Made here"]);
    let treated_back = back.group("Treated").unwrap();
    assert_eq!(treated_back.sample_ids, ["1", "2"]);
    assert_eq!(treated_back.manually_included, ["1", "2"]);
    assert_eq!(treated_back.populations.len(), 1);
    assert_eq!(setting(treated_back, "foreground"), "#0000D0");
    let reference = back.group("Reference").unwrap();
    assert_eq!(reference.sample_ids, ["2"]);
    assert_eq!(reference.criteria.len(), 1);
    assert_eq!(reference.criteria[0].function, "Contains");
    assert_eq!(setting(reference, "role"), "ws.group.dlog.compensation");
    let made = back.group("Made here").unwrap();
    assert_eq!(made.sample_ids, ["1"]);
    assert_eq!(made.manually_included, ["1"]);
    assert_eq!(setting(made, "live"), "0");
    assert_eq!(setting(made, "foreground"), "#00aa00");
    // The samples and their gates are as they were.
    assert_eq!(back.samples.len(), 2);
    assert_eq!(names_of_all(&back), names_of_all(&read_file(&wsp).unwrap()));

    // A group removed in FlowGo is not in the next save, and what FlowGo
    // wrote reads back into the same groups.
    call(&s, "groups.remove", json!({ "group": treated }));
    call(&s, "flowjo.save", json!({ "path": dir.join("fewer.wsp") }));
    let back = read_file(dir.join("fewer.wsp")).unwrap();
    let names: Vec<&str> = back.groups.iter().map(|group| group.name.as_str()).collect();
    assert_eq!(names, ["All Samples", "Reference", "Made here"]);

    // Undo takes the groups back with the import.
    for _ in 0..5 {
        call(&s, "history.undo", json!({}));
    }
    assert_eq!(call(&s, "groups.list", json!({})), json!([]));
}

fn names_of_all(workspace: &Workspace) -> Vec<Vec<&str>> {
    workspace.samples.iter().map(names).collect()
}

#[test]
fn groups_made_in_flowgo_are_written_whole() {
    let dir = scratch("whole-groups");
    let s = session(&dir);
    call(&s, "workspace.create", json!({ "path": dir.join("w.flowgo") }));
    let added = call(
        &s,
        "samples.add",
        json!({ "paths": [fixture(FIRST), fixture(SECOND)] }),
    );
    let first = added["added"][0].as_u64().unwrap();
    let file = FcsFile::open(fixture(FIRST)).unwrap();
    let (x0, x1) = (quantile(&file, 0, 0.2), quantile(&file, 0, 0.8));
    let (y0, y1) = (quantile(&file, 1, 0.2), quantile(&file, 1, 0.8));
    call(
        &s,
        "gates.add",
        json!({ "sample": first, "name": "Cells",
                "gate": { "type": "polygon", "x": 0, "y": 1, "vertices": [[x0, y0], [x1, y0], [x1, y1], [x0, y1]] } }),
    );
    let group = call(
        &s,
        "groups.create",
        json!({ "name": "Picked", "live": false, "samples": [first] }),
    )["ids"][0]
        .as_u64()
        .unwrap();
    call(&s, "groups.apply", json!({ "group": group, "from": first }));

    call(&s, "flowjo.save", json!({ "path": dir.join("w.wsp") }));
    let back = read_file(dir.join("w.wsp")).unwrap();
    let names: Vec<&str> = back.groups.iter().map(|group| group.name.as_str()).collect();
    assert_eq!(names, ["All Samples", "Picked"]);
    assert_eq!(back.groups[0].sample_ids, ["1", "2"]);
    let picked = &back.groups[1];
    assert_eq!(picked.sample_ids, ["1"]);
    assert_eq!(picked.populations.len(), 1);
    assert_eq!(picked.populations[0].name, "Cells");

    // And FlowGo reads its own file back into the same group.
    let again = scratch("whole-groups-again");
    let s = session(&again);
    let report = call(
        &s,
        "flowjo.import",
        json!({ "path": dir.join("w.wsp"), "target": again.join("w.flowgo"),
                "folders": [fixture(FIRST).parent().unwrap()] }),
    );
    assert_eq!(report["groups"], 1);
    let groups = call(&s, "groups.list", json!({}));
    assert_eq!(groups[0]["name"], "Picked");
    assert_eq!(groups[0]["members"].as_array().unwrap().len(), 1);
    assert_eq!(groups[0]["gates"], 1);
}
