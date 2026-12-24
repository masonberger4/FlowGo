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
use flowgo_wsp::layout::{ChartSpec, FigIds, LayerSpec, TextSpec, new_chart, new_editor, new_layout};
use flowgo_wsp::{
    AxisTransform, Criterion, GateDef, GateDimension, GateShape, Group, NodeSpans, ParameterName,
    PopulationKind, PopulationNode, Sample, Section, Span, TransformDef, Workspace, XmlNode, read_file,
    write_new,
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
fn a_bisector_drawn_on_a_dot_plot_is_saved_as_flowjos_two_range_gates() {
    let dir = scratch("bisector");
    let s = session(&dir);
    call(&s, "workspace.create", json!({ "path": dir.join("w.flowgo") }));
    let added = call(&s, "samples.add", json!({ "paths": [fixture(FIRST)] }));
    let sample = added["added"][0].as_u64().unwrap();
    let file = FcsFile::open(fixture(FIRST)).unwrap();
    let split = quantile(&file, 0, 0.4);
    call(
        &s,
        "gates.add",
        json!({ "sample": sample, "gate": { "type": "bisector", "x": 0, "y": 1, "split": split } }),
    );
    let now = counts(&s, sample);
    assert_eq!(now.len(), 2);

    call(&s, "flowjo.save", json!({ "path": dir.join("w.wsp") }));
    let written = read_file(dir.join("w.wsp")).unwrap();
    let saved = &written.samples[0];
    for (population, (min, max)) in saved
        .populations
        .iter()
        .zip([(None, Some(split)), (Some(split), None)])
    {
        let PopulationKind::Gate(def) = &population.kind else {
            panic!("{} is not a gate", population.name);
        };
        let GateShape::Rectangle { dimensions } = &def.shape else {
            panic!("{} is not a range gate", population.name);
        };
        assert_eq!(dimensions.len(), 1, "one dimension, as FlowJo's bisector writes");
        assert_eq!((dimensions[0].min, dimensions[0].max), (min, max));
        assert_eq!(population.count, Some(now[&population.name]));
    }

    // Read back, the halves count the same.
    let other = session(&dir.join("again"));
    let report = call(
        &other,
        "flowjo.import",
        json!({ "path": dir.join("w.wsp"), "target": dir.join("again.flowgo") }),
    );
    assert_eq!(counts(&other, report["added"][0].as_u64().unwrap()), now);
}

#[test]
fn scales_fitted_to_the_events_are_saved_for_flowjo_and_read_back() {
    let dir = scratch("fitted");
    let s = session(&dir);
    call(&s, "workspace.create", json!({ "path": dir.join("w.flowgo") }));
    let added = call(&s, "samples.add", json!({ "paths": [fixture(FIRST)] }));
    let sample = added["added"][0].as_u64().unwrap();
    let position = |session: &Session, sample: u64, name: &str| {
        call(session, "scales.list", json!({ "sample": sample }))
            .as_array()
            .unwrap()
            .iter()
            .position(|row| row["name"] == name)
            .unwrap()
    };

    // One scale of each kind that can be fitted, on three parameters.
    let mut fitted: Vec<(&str, Value)> = Vec::new();
    for (name, kind) in [("FSC-A", "linear"), ("SSC-A", "log"), ("AmCyan-A", "biex")] {
        let parameter = position(&s, sample, name);
        let scale = call(
            &s,
            "scales.fit",
            json!({ "sample": sample, "parameter": parameter, "type": kind }),
        );
        call(
            &s,
            "scales.set",
            json!({ "sample": sample, "parameter": parameter, "scale": scale }),
        );
        fitted.push((name, scale));
    }
    let report = call(&s, "flowjo.save", json!({ "path": dir.join("w.wsp") }));
    assert_eq!(report["notes"], json!([]));

    // Each is written as the element FlowJo has for that scale.
    let written = read_file(dir.join("w.wsp")).unwrap();
    let element = |name: &str| {
        let transforms = &written.samples[0].transforms;
        transforms
            .iter()
            .find(|transform| &*transform.parameter == name)
            .unwrap()
            .transform
            .element
            .clone()
    };
    assert_eq!(&*element("FSC-A"), "transforms:linear");
    assert_eq!(&*element("SSC-A"), "transforms:log");
    assert_eq!(&*element("AmCyan-A"), "transforms:biex");

    // And read back, each is the scale that was fitted.
    let other = session(&dir.join("again"));
    let report = call(
        &other,
        "flowjo.import",
        json!({ "path": dir.join("w.wsp"), "target": dir.join("again.flowgo") }),
    );
    let read = report["added"][0].as_u64().unwrap();
    let listed = call(&other, "scales.list", json!({ "sample": read }));
    for (name, scale) in &fitted {
        let row = &listed[position(&other, read, name)];
        assert_eq!(row["scale"], *scale, "{name}");
        assert_eq!(row["stored"], true, "{name}");
    }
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
        json!({ "group": controls, "name": "Reference", "synchronized": true }),
    );
    call(
        &s,
        "groups.update",
        json!({ "group": treated, "synchronized": false }),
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
    assert_eq!(setting(treated_back, "synchronized"), "0");
    let reference = back.group("Reference").unwrap();
    assert_eq!(reference.sample_ids, ["2"]);
    assert_eq!(reference.criteria.len(), 1);
    assert_eq!(reference.criteria[0].function, "Contains");
    assert_eq!(setting(reference, "role"), "ws.group.dlog.compensation");
    assert_eq!(setting(reference, "synchronized"), "1");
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
    for _ in 0..6 {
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

fn layer(sample: &str, path: &str, color: &str) -> LayerSpec {
    LayerSpec {
        sample_id: sample.into(),
        path: path.into(),
        color: color.into(),
        ..LayerSpec::default()
    }
}

/// A plate like [`plate`] whose workspace also has two layouts.
/// "Overlays" holds a histogram of four layers, one of them of a sample
/// the workspace does not have, and a figure that is not a plot. "Empty"
/// holds nothing. Returns the parameter the histogram shows as well.
fn layout_plate(name: &str) -> (PathBuf, PathBuf, String) {
    layout_plate_with(name, Vec::new())
}

/// [`layout_plate`] with more figures on "Overlays", after its two.
fn layout_plate_with(name: &str, more: Vec<XmlNode>) -> (PathBuf, PathBuf, String) {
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
    let parameter = workspace.samples[0].parameters[0].name.to_string();
    let overlay = ChartSpec {
        frame: [94.0, 77.0, 256.0, 256.0],
        x: parameter.clone(),
        y: String::new(),
        modal: true,
        legend: true,
        layers: vec![
            layer("1", "Cells/Low", "#CCCCCC"),
            LayerSpec {
                text: "Reference".into(),
                control: true,
                ..layer("2", "Cells", "#ff0000")
            },
            layer("1", "", "#0000ff"),
            layer("9", "Cells", "#00ff00"),
        ],
    };
    let mut overlays = new_layout("Overlays", [612.0, 792.0], "All Samples");
    overlays.child_mut("FigList").unwrap().children = vec![
        new_chart(&overlay, 0, &mut FigIds::at(1_793_135_746_949)),
        XmlNode::new(
            "FigColorLegend",
            &[
                ("x", "69"),
                ("y", "348"),
                ("width", "70"),
                ("height", "12"),
                ("z", "5"),
            ],
        ),
    ];
    overlays.child_mut("FigList").unwrap().children.extend(more);
    let mut editor = new_editor("Layout plate.wsp");
    editor.set("current", "Overlays");
    editor.children.splice(
        0..0,
        [overlays, new_layout("Empty", [612.0, 792.0], "All Samples")],
    );
    workspace.sections.push(Section {
        name: "LayoutEditor".into(),
        span: Span::default(),
        node: Some(editor),
    });
    let wsp = dir.join("Layout plate.wsp");
    let mut out = Vec::new();
    write_new(&workspace, |sample| keywords[&sample.id].clone(), &mut out).unwrap();
    fs::write(&wsp, out).unwrap();
    (dir, wsp, parameter)
}

fn layout_named<'a>(layouts: &'a Value, name: &str) -> &'a Value {
    layouts
        .as_array()
        .unwrap()
        .iter()
        .find(|layout| layout["name"] == name)
        .unwrap_or_else(|| panic!("no layout {name}"))
}

/// The plots of a layout of a FlowJo workspace, as plain values.
fn charts_of(workspace: &Workspace, name: &str) -> Vec<ChartSpec> {
    workspace
        .layouts()
        .into_iter()
        .find(|layout| layout.name() == name)
        .unwrap_or_else(|| panic!("no layout {name}"))
        .charts()
        .iter()
        .map(|chart| ChartSpec::of(chart.node()))
        .collect()
}

#[test]
fn layouts_come_in_with_a_flowjo_workspace_and_go_back_out() {
    let (dir, wsp, parameter) = layout_plate("layouts");
    let s = session(&dir);
    let report = call(
        &s,
        "flowjo.import",
        json!({ "path": wsp, "target": dir.join("w.flowgo") }),
    );
    assert_eq!(report["layouts"], 2);
    let left_out: Vec<&str> = report["left_out"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .filter(|line| line.starts_with("layout"))
        .collect();
    assert_eq!(
        left_out,
        [
            "layout \"Overlays\": left out 1 layer of samples that were not imported",
            "layouts: figures FlowGo does not draw were left out (1 FigColorLegend); they stay in the FlowJo \
             file",
        ]
    );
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
    let low = population_id(&s, first, "Low");
    let cells = population_id(&s, second, "Cells");

    // The layouts are FlowGo layouts now: the page, the plot and the
    // layers whose samples came in.
    let layouts = call(&s, "layouts.list", json!({}));
    assert_eq!(layouts.as_array().unwrap().len(), 2);
    assert_eq!(layout_named(&layouts, "Empty")["items"], json!([]));
    let overlays = layout_named(&layouts, "Overlays").clone();
    assert_eq!(overlays["page"], json!({ "width": 612.0, "height": 792.0 }));
    assert_eq!(
        overlays["items"],
        json!([{
            "id": 1,
            "kind": "plot",
            "x": 94.0,
            "y": 77.0,
            "width": 256.0,
            "height": 256.0,
            "x_param": parameter,
            "y_param": null,
            "y_mode": "modal",
            "legend": true,
            "layers": [
                { "sample": first, "population": low, "color": "#cccccc", "label": null },
                { "sample": second, "population": cells, "color": "#ff0000", "label": "Reference", "control": true },
                { "sample": first, "population": null, "color": "#0000ff", "label": null },
            ],
        }])
    );
    // The imported page can be drawn.
    match dispatch(&s, "layouts.render", json!({ "id": overlays["id"] })) {
        Ok(Reply::Frame(frame)) => assert_eq!(&frame.data[..4], b"\x89PNG", "{}", frame.header),
        other => panic!("layouts.render gave {other:?}"),
    }

    // Untouched layouts go back exactly as FlowJo wrote them.
    call(&s, "flowjo.save", json!({ "path": dir.join("same.wsp") }));
    assert_eq!(fs::read(dir.join("same.wsp")).unwrap(), fs::read(&wsp).unwrap());

    // Move the plot, recolour its first layer, drop the control and add a
    // layer; rename the other layout; make a third with a plot and a text.
    let mut changed = overlays.clone();
    let plot = &mut changed["items"][0];
    plot["x"] = json!(120.0);
    plot["y_mode"] = json!("count");
    plot["layers"][0]["color"] = json!("#123456");
    plot["layers"].as_array_mut().unwrap().remove(1);
    plot["layers"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "sample": second, "population": cells, "color": "#aa00aa" }));
    call(
        &s,
        "layouts.update",
        json!({ "id": overlays["id"], "layout": changed }),
    );
    let mut blank = layout_named(&layouts, "Empty").clone();
    blank["name"] = json!("Blank");
    blank["items"] = json!([{
        "id": 1, "kind": "plot", "x": 72.0, "y": 72.0, "width": 216.0, "height": 216.0,
        "x_param": parameter, "y_mode": "count",
        "layers": [{ "sample": second, "color": "#3b6fd4" }],
    }]);
    call(
        &s,
        "layouts.update",
        json!({ "id": blank["id"], "layout": blank }),
    );
    let made = call(&s, "layouts.create", json!({ "name": "Made here" }));
    let made_id = made["ids"][0].as_u64().unwrap();
    call(
        &s,
        "layouts.update",
        json!({ "id": made_id, "layout": {
            "name": "Made here",
            "page": { "width": 612.0, "height": 792.0 },
            "items": [
                {
                    "id": 1, "kind": "plot", "x": 72.5, "y": 72.0, "width": 216.0, "height": 216.0,
                    "x_param": parameter, "y_param": parameter,
                    "layers": [{ "sample": first, "population": low, "color": "#3b6fd4" }],
                },
                { "id": 2, "kind": "text", "x": 72.0, "y": 40.0, "text": "Title", "size": 14.0 },
            ],
        }}),
    );

    let saved = call(&s, "flowjo.save", json!({ "path": dir.join("edited.wsp") }));
    assert_eq!(saved["notes"], json!([]));
    let before = read_file(&wsp).unwrap();
    let back = read_file(dir.join("edited.wsp")).unwrap();
    let names: Vec<&str> = back.layouts().iter().map(|layout| layout.name()).collect();
    assert_eq!(names, ["Overlays", "Blank", "Made here"]);

    let was = &charts_of(&before, "Overlays")[0];
    let now = &charts_of(&back, "Overlays")[0];
    assert_eq!(now.frame, [120.0, 77.0, 256.0, 256.0]);
    assert!(!now.modal);
    assert_eq!((now.x.as_str(), now.y.as_str()), (parameter.as_str(), ""));
    let shown: Vec<(&str, &str, &str)> = now
        .layers
        .iter()
        .map(|layer| {
            (
                layer.sample_id.as_str(),
                layer.path.as_str(),
                layer.color.as_str(),
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            ("1", "Cells/Low", "#123456"),
            ("1", "", "#0000ff"),
            ("2", "Cells", "#aa00aa"),
            // The layer of the sample FlowGo never had is still there.
            ("9", "Cells", "#00ff00"),
        ]
    );
    assert!(!now.layers[2].control && now.layers[2].text.is_empty());
    // What FlowGo does not model of the plot is as FlowJo wrote it, and
    // so is the figure that is not a plot.
    let figures = |workspace: &Workspace| -> Vec<XmlNode> {
        let layouts = workspace.layouts();
        layouts[0].node().child("FigList").unwrap().children.clone()
    };
    let (old, new) = (figures(&before), figures(&back));
    assert_eq!(new.len(), 2);
    assert_eq!(new[1].name, "FigColorLegend");
    assert_eq!(new[1].attributes, old[1].attributes);
    assert_eq!(new[0].attr("figID"), old[0].attr("figID"));
    for kept in ["Annotation", "Ancestry", "Multigraph"] {
        assert_eq!(
            new[0].child(kept).unwrap().attributes,
            old[0].child(kept).unwrap().attributes
        );
    }
    assert_eq!(was.layers.len(), 4);
    assert_eq!(new[0].child("Legend").unwrap().attr("rows"), Some("5"));

    let made = &charts_of(&back, "Made here");
    assert_eq!(made.len(), 1);
    // Whole points: FlowJo wrote no fractions.
    assert_eq!(made[0].frame, [73.0, 72.0, 216.0, 216.0]);
    assert_eq!(made[0].y, parameter);
    assert_eq!(made[0].layers.len(), 1);
    assert_eq!(made[0].layers[0].path, "Cells/Low");
    // The layout FlowJo had as an empty one holds the plot it was given.
    let blank = &charts_of(&back, "Blank");
    assert_eq!(blank.len(), 1);
    assert_eq!(blank[0].layers[0].sample_id, "2");
    assert!(!blank[0].modal);
    // The samples and their gates are as they were.
    assert_eq!(names_of_all(&back), names_of_all(&before));

    // What FlowGo wrote comes back in as the same layouts.
    let again = session(&dir);
    let report = call(
        &again,
        "flowjo.import",
        json!({ "path": dir.join("edited.wsp"), "target": dir.join("again.flowgo") }),
    );
    assert_eq!(report["layouts"], 3);
    let reread = call(&again, "layouts.list", json!({}));
    let plot = &layout_named(&reread, "Overlays")["items"][0];
    assert_eq!(plot["x"], 120.0);
    assert_eq!(plot["y_mode"], "count");
    assert_eq!(plot["layers"].as_array().unwrap().len(), 3);
    assert_eq!(plot["layers"][0]["color"], "#123456");
    let made = &layout_named(&reread, "Made here")["items"];
    assert_eq!(made.as_array().unwrap().len(), 2);
    assert_eq!(made[0]["y_param"], parameter);
    // The text went out as a text box where it was, as large as its
    // words need, without a line around it.
    assert_eq!(made[1]["text"], "Title");
    assert_eq!((&made[1]["x"], &made[1]["y"]), (&json!(72.0), &json!(40.0)));
    assert_eq!(made[1]["height"], json!(36.0));
    assert_eq!(made[1].get("border"), None);
    // And goes out again unchanged.
    call(&again, "flowjo.save", json!({ "path": dir.join("again.wsp") }));
    assert_eq!(
        fs::read(dir.join("again.wsp")).unwrap(),
        fs::read(dir.join("edited.wsp")).unwrap()
    );

    // A layout removed in FlowGo is not in the next save, and FlowJo's
    // editor opens on a layout that is still there.
    call(&s, "layouts.remove", json!({ "id": overlays["id"] }));
    call(&s, "flowjo.save", json!({ "path": dir.join("fewer.wsp") }));
    let back = read_file(dir.join("fewer.wsp")).unwrap();
    let names: Vec<&str> = back.layouts().iter().map(|layout| layout.name()).collect();
    assert_eq!(names, ["Blank", "Made here"]);
    let editor = back.section("LayoutEditor").unwrap().node.as_ref().unwrap();
    assert_eq!(editor.attr("current"), Some("Blank"));

    // Undo takes the layouts back with the import.
    for _ in 0..6 {
        call(&s, "history.undo", json!({}));
    }
    assert_eq!(call(&s, "layouts.list", json!({})), json!([]));
}

/// A text box with the attributes FlowJo 10.10.1 wrote for one, and words
/// in FlowJo's markup: `content` is the text of its `Content` element.
fn flowjo_text_box(frame: [&str; 4], content: &str) -> XmlNode {
    let mut text = XmlNode::new(
        "StyledText",
        &[
            ("x", frame[0]),
            ("y", frame[1]),
            ("width", frame[2]),
            ("height", frame[3]),
            ("lineWeight", "Normal"),
            ("fill", "#ffffff"),
            ("stroke", "#000000"),
            ("lineStyle", "Solid"),
            ("gradientColor", "#808080"),
            ("gradientStyle", "le.gradientstyle.none"),
            ("enabled", "1"),
            ("xScale", "1"),
            ("yScale", "1"),
            ("aspectRatioLock", "0"),
            ("alpha", "1"),
            (
                "figID",
                "com.treestar.layout.presentation.FigStyledText@1a2b3c4#1790000000000",
            ),
            ("rotation", "0"),
            ("lock", "0"),
            ("sizeLock", "0"),
            ("contentLock", "0"),
            ("wantsDrops", "0"),
            ("autoFitContents", "0"),
            ("autoMinimumSize", "1"),
            ("padding", "5,5,5,5"),
            ("z", "20"),
        ],
    );
    let mut words = XmlNode::new("Content", &[]);
    words.text = content.to_owned();
    text.children.push(words);
    text
}

/// The text boxes of a layout of a FlowJo workspace, as their elements.
fn text_boxes<'a>(workspace: &'a Workspace, name: &str) -> Vec<&'a XmlNode> {
    workspace
        .layouts()
        .into_iter()
        .find(|layout| layout.name() == name)
        .unwrap_or_else(|| panic!("no layout {name}"))
        .node()
        .child("FigList")
        .unwrap()
        .children_named("StyledText")
        .collect()
}

#[test]
fn text_boxes_come_in_with_a_flowjo_workspace_and_go_back_out() {
    // FlowJo's markup, escaped as FlowJo escapes it: one paragraph whose
    // lines are broken inside the words, and one with a word in bold.
    const TITLE: &str = "&lt;p style=&quot;margin-top:0;&quot;&gt;&#xA;&#xA;      &lt;font face=&quot;SansSerif&quot; color=&quot;#000000&quot; style=&quot;font-size:11pt;&quot;&gt;Histograms of &#xA;&#xA;      every well&#xA;&#xA;&lt;/font&gt;    &lt;/p&gt;&#xA;&#xA;";
    const NOTE: &str = "&#xA;    &lt;p style=&quot;margin-top:0;&quot;&gt;&#xA;      &lt;font color=&quot;#cc0000&quot; face=&quot;Serif&quot; style=&quot;font-size:9pt;&quot;&gt;Gated on &lt;b&gt;live&lt;/b&gt; cells&lt;/font&gt;&#xA;    &lt;/p&gt;&#xA;    &lt;p style=&quot;margin-top:0;&quot;&gt;&#xA;      &lt;font color=&quot;#cc0000&quot; face=&quot;Serif&quot; style=&quot;font-size:9pt;&quot;&gt;n = 3 &amp;amp; more&lt;/font&gt;&#xA;    &lt;/p&gt;&#xA;";
    let (dir, wsp, _parameter) = layout_plate_with(
        "text-boxes",
        vec![
            flowjo_text_box(["380", "77", "164", "40"], TITLE),
            flowjo_text_box(["380", "140", "180", "60"], NOTE),
        ],
    );
    let s = session(&dir);
    let report = call(
        &s,
        "flowjo.import",
        json!({ "path": wsp, "target": dir.join("w.flowgo") }),
    );
    // Only the figure that is neither a plot nor a text box is left out.
    assert!(
        report["left_out"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .any(|line| line.contains("(1 FigColorLegend)"))
    );
    let layouts = call(&s, "layouts.list", json!({}));
    let overlays = layout_named(&layouts, "Overlays").clone();
    let items = overlays["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!(items[0]["kind"], "plot");
    assert_eq!(
        items[1],
        json!({
            "id": 2, "kind": "text", "x": 380.0, "y": 77.0, "text": "Histograms of every well", "size": 11.0,
            "width": 164.0, "height": 40.0, "color": "#000000", "border": "#000000",
        })
    );
    assert_eq!(
        items[2],
        json!({
            "id": 3, "kind": "text", "x": 380.0, "y": 140.0, "text": "Gated on live cells\nn = 3 & more",
            "size": 9.0, "width": 180.0, "height": 60.0, "color": "#cc0000", "border": "#000000",
        })
    );
    match dispatch(&s, "layouts.render", json!({ "id": overlays["id"] })) {
        Ok(Reply::Frame(frame)) => assert_eq!(&frame.data[..4], b"\x89PNG", "{}", frame.header),
        other => panic!("layouts.render gave {other:?}"),
    }

    // Untouched, the file goes back exactly as FlowJo wrote it.
    call(&s, "flowjo.save", json!({ "path": dir.join("same.wsp") }));
    assert_eq!(fs::read(dir.join("same.wsp")).unwrap(), fs::read(&wsp).unwrap());

    // Move and widen the second box: its start tag changes, and its words
    // stay in FlowJo's markup, bold and all.
    let mut changed = overlays.clone();
    changed["items"][2]["x"] = json!(300.0);
    changed["items"][2]["width"] = json!(260.0);
    call(
        &s,
        "layouts.update",
        json!({ "id": overlays["id"], "layout": changed }),
    );
    let saved = call(&s, "flowjo.save", json!({ "path": dir.join("moved.wsp") }));
    assert_eq!(saved["notes"], json!([]));
    let before = read_file(&wsp).unwrap();
    let back = read_file(dir.join("moved.wsp")).unwrap();
    let (old, new) = (text_boxes(&before, "Overlays"), text_boxes(&back, "Overlays"));
    assert_eq!(new.len(), 2);
    assert_eq!(new[0], old[0]);
    assert_eq!(new[1].children, old[1].children);
    assert_eq!(new[1].child("Content").unwrap().text, NOTE);
    let differs: Vec<(&str, &str)> = new[1]
        .attributes
        .iter()
        .zip(&old[1].attributes)
        .filter(|(new, old)| new != old)
        .map(|((name, value), _)| (name.as_str(), value.as_str()))
        .collect();
    assert_eq!(differs, [("x", "300"), ("width", "260")]);

    // New words and a new colour for the first box, the second one gone,
    // and two texts made in FlowGo: a box with a blue line around it, and
    // words alone.
    let mut changed = changed.clone();
    changed["items"][1]["text"] = json!("Histograms\nof wells A1 to A3");
    changed["items"][1]["color"] = json!("#0033cc");
    changed["items"].as_array_mut().unwrap().remove(2);
    changed["items"].as_array_mut().unwrap().extend([
        json!({
            "id": 7, "kind": "text", "x": 60.0, "y": 400.0, "text": "Made in FlowGo, 5 µm", "size": 12.0,
            "width": 200.0, "height": 50.0, "border": "#336699",
        }),
        json!({ "id": 8, "kind": "text", "x": 60.0, "y": 500.0, "text": "A line", "size": 14.0 }),
    ]);
    call(
        &s,
        "layouts.update",
        json!({ "id": overlays["id"], "layout": changed }),
    );
    let saved = call(&s, "flowjo.save", json!({ "path": dir.join("edited.wsp") }));
    assert_eq!(saved["notes"], json!([]));
    let back = read_file(dir.join("edited.wsp")).unwrap();
    let new = text_boxes(&back, "Overlays");
    let specs: Vec<TextSpec> = new.iter().map(|text| TextSpec::of(text)).collect();
    assert_eq!(specs.len(), 3);
    assert_eq!(
        specs[0],
        TextSpec {
            frame: [380.0, 77.0, 164.0, 40.0],
            text: "Histograms\nof wells A1 to A3".to_owned(),
            size: 11.0,
            color: "#0033cc".to_owned(),
            border: Some("#000000".to_owned()),
        }
    );
    // It is still FlowJo's figure, with new words. Its two lines need a
    // higher box than it has: FlowJo and FlowGo both draw it higher.
    assert_eq!(new[0].attributes, old[0].attributes);
    assert_eq!(
        specs[1],
        TextSpec {
            frame: [60.0, 400.0, 200.0, 50.0],
            text: "Made in FlowGo, 5 µm".to_owned(),
            size: 12.0,
            color: "#000000".to_owned(),
            border: Some("#336699".to_owned()),
        }
    );
    assert_eq!(
        (new[1].attr("lineWeight"), new[1].attr("stroke")),
        (Some("Normal"), Some("#336699"))
    );
    // The words alone are a box where they were, as large as they need:
    // 8 points on every side of one line of 14 points. It has no line.
    assert_eq!(specs[2].text, "A line");
    assert_eq!(specs[2].frame[..2], [60.0, 500.0]);
    assert!((45.0..65.0).contains(&specs[2].frame[2]), "{:?}", specs[2].frame);
    assert_eq!(specs[2].frame[3], 36.0);
    assert_eq!(specs[2].border, None);
    assert_eq!(new[2].attr("lineWeight"), Some("NoLine"));
    // Each new figure is in front of the ones the layout had.
    let figures = &back.layouts()[0].node().child("FigList").unwrap().children;
    let stack: Vec<(&str, &str)> = figures
        .iter()
        .map(|figure| (figure.name.as_str(), figure.attr("z").unwrap()))
        .collect();
    assert_eq!(
        stack,
        [
            ("ChartData", "0"),
            ("FigColorLegend", "5"),
            ("StyledText", "20"),
            ("StyledText", "21"),
            ("StyledText", "22"),
        ]
    );

    // What FlowGo wrote comes back in as the same texts, and goes out
    // again unchanged.
    let again = session(&dir);
    call(
        &again,
        "flowjo.import",
        json!({ "path": dir.join("edited.wsp"), "target": dir.join("again.flowgo") }),
    );
    let reread = call(&again, "layouts.list", json!({}));
    let items = layout_named(&reread, "Overlays")["items"]
        .as_array()
        .unwrap()
        .clone();
    let texts: Vec<(&str, f64, &str, Option<&str>)> = items[1..]
        .iter()
        .map(|item| {
            (
                item["text"].as_str().unwrap(),
                item["size"].as_f64().unwrap(),
                item["color"].as_str().unwrap(),
                item.get("border").and_then(Value::as_str),
            )
        })
        .collect();
    assert_eq!(
        texts,
        [
            ("Histograms\nof wells A1 to A3", 11.0, "#0033cc", Some("#000000")),
            ("Made in FlowGo, 5 µm", 12.0, "#000000", Some("#336699")),
            ("A line", 14.0, "#000000", None),
        ]
    );
    call(&again, "flowjo.save", json!({ "path": dir.join("again.wsp") }));
    assert_eq!(
        fs::read(dir.join("again.wsp")).unwrap(),
        fs::read(dir.join("edited.wsp")).unwrap()
    );

    // Undo of the last change brings the removed box back for the save.
    call(&s, "history.undo", json!({}));
    call(&s, "flowjo.save", json!({ "path": dir.join("undone.wsp") }));
    assert_eq!(
        fs::read(dir.join("undone.wsp")).unwrap(),
        fs::read(dir.join("moved.wsp")).unwrap()
    );
}

#[test]
fn layouts_made_in_flowgo_are_written_whole() {
    let (dir, _wsp) = plate("layouts-whole");
    let s = session(&dir);
    call(&s, "workspace.create", json!({ "path": dir.join("w.flowgo") }));
    let added = call(
        &s,
        "samples.add",
        json!({ "paths": [dir.join("fcs").join(FIRST)] }),
    );
    let sample = added["added"][0].as_u64().unwrap();
    let parameter = FcsFile::open(dir.join("fcs").join(FIRST)).unwrap().parameters()[0]
        .name
        .clone();
    let made = call(&s, "layouts.create", json!({ "name": "Overlays" }));
    call(
        &s,
        "layouts.update",
        json!({ "id": made["ids"][0], "layout": {
            "name": "Overlays",
            "page": { "width": 612.0, "height": 792.0 },
            "items": [{
                "id": 1, "kind": "plot", "x": 72.0, "y": 72.0, "width": 216.0, "height": 216.0,
                "x_param": parameter, "y_mode": "modal", "legend": false,
                "layers": [{ "sample": sample, "color": "#3b6fd4", "label": "All events" }],
            }, {
                "id": 2, "kind": "text", "x": 320.0, "y": 72.0, "width": 150.0, "height": 44.0,
                "text": "All events\nof one sample", "size": 11.0, "color": "#2e9e5b", "border": "#000000",
            }],
        }}),
    );
    let saved = call(&s, "flowjo.save", json!({ "path": dir.join("whole.wsp") }));
    assert_eq!(saved["notes"], json!([]));
    let back = read_file(dir.join("whole.wsp")).unwrap();
    let editor = back.section("LayoutEditor").unwrap().node.as_ref().unwrap();
    assert_eq!(editor.attr("title"), Some("FlowJo Layouts: whole.wsp"));
    assert_eq!(editor.attr("current"), Some("Overlays"));
    let charts = charts_of(&back, "Overlays");
    assert_eq!(charts.len(), 1);
    assert_eq!(charts[0].frame, [72.0, 72.0, 216.0, 216.0]);
    assert!(charts[0].modal && !charts[0].legend);
    assert_eq!(charts[0].layers.len(), 1);
    assert_eq!(charts[0].layers[0].sample_id, back.samples[0].id);
    assert_eq!(charts[0].layers[0].text, "All events");
    let texts = text_boxes(&back, "Overlays");
    assert_eq!(texts.len(), 1);
    assert_eq!(
        TextSpec::of(texts[0]),
        // Two lines of 11 points need a box 48 points high.
        TextSpec {
            frame: [320.0, 72.0, 150.0, 48.0],
            text: "All events\nof one sample".to_owned(),
            size: 11.0,
            color: "#2e9e5b".to_owned(),
            border: Some("#000000".to_owned()),
        }
    );
    assert_eq!(texts[0].attr("z"), Some("1"));
}

/// A workspace with one FlowJo table, "Stats": a frequency column
/// renamed "Low cells", a median of the first parameter, and a formula
/// column "Twice" of the first, in that order.
fn table_plate(name: &str) -> (PathBuf, PathBuf) {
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
    let parameter = workspace.samples[0].parameters[0].name.to_string();
    let column = |attributes: &[(&str, &str)]| XmlNode::new("TColumn", attributes);
    let mut table = XmlNode::new("Table", &[("name", "Stats"), ("isBatch", "0")]);
    let labelled = format!("{parameter} :: Label");
    table.children = vec![
        column(&[
            ("analysisPath", "Cells/Low"),
            ("statistic", "fj.stat.freqofparent"),
            ("parameterName", ""),
            ("rename", "Low cells"),
            ("formula", ""),
            ("ishiddencolumn", "0"),
            ("valueType", "statistic"),
        ]),
        column(&[
            ("analysisPath", "Cells"),
            ("statistic", "Median"),
            ("parameterName", &labelled),
            ("rename", ""),
            ("formula", ""),
            ("ishiddencolumn", "0"),
            ("valueType", "statistic"),
        ]),
        column(&[
            ("analysisPath", "Cells"),
            ("statistic", "Count"),
            ("parameterName", ""),
            ("name", "Twice"),
            ("formula", "<Cell column=\"Low cells\"/>*2"),
            ("valueType", "statistic"),
        ]),
    ];
    let mut editor = XmlNode::new("TableEditor", &[("title", "Tables"), ("current", "Stats")]);
    editor.children = vec![table];
    workspace.sections.push(Section {
        name: "TableEditor".into(),
        span: Span::default(),
        node: Some(editor),
    });
    let wsp = dir.join("Table plate.wsp");
    let mut out = Vec::new();
    write_new(&workspace, |sample| keywords[&sample.id].clone(), &mut out).unwrap();
    fs::write(&wsp, out).unwrap();

    (dir, wsp)
}

#[test]
fn tables_come_in_with_a_flowjo_workspace() {
    let (dir, wsp) = table_plate("tables");
    let s = session(&dir);
    let report = call(
        &s,
        "flowjo.import",
        json!({ "path": wsp, "target": dir.join("w.flowgo") }),
    );
    assert_eq!(report["tables"], 1);
    assert_eq!(report["left_out"], json!([]), "{report}");
    let tables = call(&s, "tables.list", json!({}));
    let id = tables[0]["id"].as_u64().unwrap();
    assert_eq!(tables[0]["name"], "Stats");
    assert_eq!(
        tables[0]["columns"].as_array().unwrap().len(),
        3,
        "the formula column comes in"
    );
    assert_eq!(tables[0]["headers"][0], "Low cells");
    assert_eq!(tables[0]["columns"][2]["kind"], "formula");
    assert_eq!(tables[0]["headers"][2], "Twice");

    let preview = call(&s, "tables.preview", json!({ "id": id, "summary_rows": false }));
    // The first file has the parameter; the second does not, and says so.
    let rows = preview["rows"].as_array().unwrap();
    assert!(
        rows[0]["cells"].as_array().unwrap().iter().all(|c| c != ""),
        "{preview}"
    );
    assert!(rows[1]["cells"][0].as_str().unwrap().ends_with('%'));
    // The formula doubles the frequency on each row.
    for row in rows {
        let percent: f64 = row["cells"][0]
            .as_str()
            .unwrap()
            .trim_end_matches(" %")
            .parse()
            .unwrap();
        let twice: f64 = row["cells"][2].as_str().unwrap().parse().unwrap();
        assert!((twice - 2.0 * percent).abs() < 1.0, "{row}");
    }
    assert_eq!(rows[1]["cells"][1], "");
    assert_eq!(preview["problems"].as_array().unwrap().len(), 1, "{preview}");

    // A second import of the same file does not make the table again.
    let again = call(&s, "flowjo.import", json!({ "path": wsp }));
    assert_eq!(again["tables"], 0);
}

fn table_section(workspace: &Workspace) -> &XmlNode {
    workspace.section("TableEditor").unwrap().node.as_ref().unwrap()
}

fn columns_of<'a>(editor: &'a XmlNode, table: &str) -> Vec<&'a XmlNode> {
    editor
        .children_named("Table")
        .find(|node| node.attr("name") == Some(table))
        .unwrap()
        .children_named("TColumn")
        .collect()
}

#[test]
fn tables_go_back_out_on_save_for_flowjo() {
    let (dir, wsp) = table_plate("tables-out");
    let s = session(&dir);
    call(
        &s,
        "flowjo.import",
        json!({ "path": wsp, "target": dir.join("w.flowgo") }),
    );

    // Untouched, the table goes back as FlowJo wrote it.
    call(&s, "flowjo.save", json!({ "path": dir.join("same.wsp") }));
    assert_eq!(fs::read(dir.join("same.wsp")).unwrap(), fs::read(&wsp).unwrap());

    let tables = call(&s, "tables.list", json!({}));
    let id = tables[0]["id"].as_u64().unwrap();
    let mut table = json!({ "name": tables[0]["name"], "columns": tables[0]["columns"] });

    // One row per condition is FlowGo's own, and does not touch the file.
    let mut by_condition = table.clone();
    by_condition["conditions"] = json!({ "by": ["Stain"] });
    call(&s, "tables.update", json!({ "id": id, "table": by_condition }));
    call(&s, "flowjo.save", json!({ "path": dir.join("conditions.wsp") }));
    assert_eq!(
        fs::read(dir.join("conditions.wsp")).unwrap(),
        fs::read(&wsp).unwrap()
    );

    table["name"] = json!("Stats 2");
    table["columns"][0]["rename"] = json!("Low");
    table["columns"][1]["hidden"] = json!(true);
    table["columns"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "kind": "keyword", "name": "$FIL" }));
    call(&s, "tables.update", json!({ "id": id, "table": table }));
    call(
        &s,
        "tables.create",
        json!({ "name": "Mine", "columns": [
            { "kind": "statistic", "path": ["Cells"], "stat": "count" },
            { "kind": "formula", "formula": "<Cell column=\"Cells | Count\"/>/2", "rename": "Half" },
        ] }),
    );
    let saved = call(&s, "flowjo.save", json!({ "path": dir.join("edited.wsp") }));
    assert_eq!(saved["notes"], json!([]), "{saved}");

    let back = read_file(dir.join("edited.wsp")).unwrap();
    let editor = table_section(&back);
    let names: Vec<&str> = back.tables().iter().map(|t| t.name()).collect();
    assert_eq!(names, ["Stats 2", "Mine"]);
    assert_eq!(editor.attr("current"), Some("Stats 2"));
    let columns = columns_of(editor, "Stats 2");
    assert_eq!(columns.len(), 4);
    assert_eq!(columns[0].attr("rename"), Some("Low"));
    assert_eq!(columns[1].attr("ishiddencolumn"), Some("1"));
    assert_eq!(
        columns[2].attr("formula"),
        Some("<Cell column=\"Low cells\"/>*2"),
        "the formula column stays where it was"
    );
    assert_eq!(columns[3].attr("valueType"), Some("keyword"));
    assert_eq!(columns[3].attr("keyword"), Some("$FIL"));
    let mine = columns_of(editor, "Mine");
    assert_eq!(mine[0].attr("statistic"), Some("Count"));
    assert_eq!(mine[0].attr("analysisPath"), Some("Cells"));
    assert_eq!(
        mine[1].attr("formula"),
        Some("<Cell column=\"Cells | Count\"/>/2")
    );
    assert_eq!(mine[1].attr("rename"), Some("Half"));
    let table = back
        .tables()
        .into_iter()
        .find(|t| t.name() == "Mine")
        .unwrap()
        .node()
        .clone();
    let iteration = table.child("Iteration").unwrap();
    assert_eq!(iteration.attr("groupName"), Some("All Samples"));

    // FlowGo reads back what it wrote.
    let other = scratch("tables-out-back");
    let again = session(&other);
    call(
        &again,
        "flowjo.import",
        json!({ "path": dir.join("edited.wsp"), "target": other.join("w.flowgo") }),
    );
    let read = call(&again, "tables.list", json!({}));
    let by_name = |name: &str| {
        read.as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == name)
            .unwrap()
            .clone()
    };
    let stats = by_name("Stats 2");
    let mut want = table_columns(&call(&s, "tables.list", json!({})), "Stats 2");
    assert_eq!(stats["columns"], want.take());
    assert_eq!(by_name("Mine")["columns"][0]["stat"], "count");

    // A table removed in FlowGo is removed from the file.
    call(&s, "tables.remove", json!({ "id": id }));
    call(&s, "flowjo.save", json!({ "path": dir.join("removed.wsp") }));
    let back = read_file(dir.join("removed.wsp")).unwrap();
    let names: Vec<&str> = back.tables().iter().map(|t| t.name()).collect();
    assert_eq!(names, ["Mine"]);
    assert_eq!(table_section(&back).attr("current"), Some("Mine"));
}

fn table_columns(tables: &Value, name: &str) -> Value {
    tables
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == name)
        .unwrap()["columns"]
        .clone()
}

#[test]
fn tables_made_in_flowgo_are_written_whole() {
    let (dir, _wsp) = plate("tables-whole");
    let s = session(&dir);
    call(&s, "workspace.create", json!({ "path": dir.join("w.flowgo") }));
    call(
        &s,
        "samples.add",
        json!({ "paths": [dir.join("fcs").join(FIRST)] }),
    );
    let parameter = FcsFile::open(dir.join("fcs").join(FIRST)).unwrap().parameters()[0]
        .name
        .clone();
    let columns = json!([
        { "kind": "statistic", "path": [], "stat": "count", "rename": "Events" },
        { "kind": "statistic", "path": [], "stat": "geometric_mean", "parameter": parameter },
        { "kind": "statistic", "path": [], "stat": "percentile", "parameter": parameter, "percentile": 25.0 },
        { "kind": "statistic", "path": [], "stat": "mad_percent", "parameter": parameter, "hidden": true },
    ]);
    call(
        &s,
        "tables.create",
        json!({ "name": "Summary", "columns": columns }),
    );
    call(&s, "layouts.create", json!({ "name": "Page" }));
    let saved = call(&s, "flowjo.save", json!({ "path": dir.join("whole.wsp") }));
    assert_eq!(saved["notes"], json!([]), "{saved}");

    let back = read_file(dir.join("whole.wsp")).unwrap();
    let order: Vec<&str> = back.sections.iter().map(|s| s.name.as_str()).collect();
    let tables = order.iter().position(|n| *n == "TableEditor").unwrap();
    let layouts = order.iter().position(|n| *n == "LayoutEditor").unwrap();
    assert!(tables < layouts, "{order:?}");
    let editor = table_section(&back);
    assert_eq!(editor.attr("title"), Some("FlowJo Tables: whole.wsp"));
    assert_eq!(editor.attr("current"), Some("Summary"));
    let written = columns_of(editor, "Summary");
    assert_eq!(written[1].attr("statistic"), Some("Geometric Mean"));
    assert_eq!(
        written[1].attr("parameterName").unwrap().split(" :: ").next(),
        Some(parameter.as_str())
    );
    assert_eq!(
        written[1].attr("originalSample"),
        Some(back.samples[0].id.as_str())
    );

    // FlowGo reads back the same table.
    let other = scratch("tables-whole-back");
    let again = session(&other);
    call(
        &again,
        "flowjo.import",
        json!({ "path": dir.join("whole.wsp"), "target": other.join("w.flowgo") }),
    );
    let read = call(&again, "tables.list", json!({}));
    assert_eq!(read[0]["columns"], columns_with_defaults(&columns));
}

/// The columns as `tables.list` gives them back, with `hidden` filled in.
fn columns_with_defaults(columns: &Value) -> Value {
    let mut columns = columns.clone();
    for column in columns.as_array_mut().unwrap() {
        if column.get("hidden").is_none() {
            column["hidden"] = json!(false);
        }
    }
    columns
}
