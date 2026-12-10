//! Exporting a population's events as FCS and CSV files.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use flowgo_fcs::FcsFile;
use flowgo_fcs::write::{FcsWriter, WriteParameter};
use serde_json::{Value, json};

const SAMPLE: &str = "fortessa_fcs3.0_float_be.fcs";

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../flowgo-fcs/tests/data/public")
        .join(name)
}

fn call(session: &Session, command: &str, arguments: Value) -> Value {
    match dispatch(session, command, arguments) {
        Ok(Reply::Json(value)) => value,
        other => panic!("{command} gave {other:?}"),
    }
}

fn refused(session: &Session, command: &str, arguments: Value) -> String {
    match dispatch(session, command, arguments) {
        Err(error) => error.code.to_owned(),
        other => panic!("{command} gave {other:?}"),
    }
}

/// A workspace with the sample in it twice (two copies of the file), a
/// range gate on the first, and the ids.
fn workspace(name: &str) -> (Session, PathBuf, u64, u64, u64) {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "flowgo-export-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    // A second file with the same events, written anew so it is not the
    // same file.
    let copy = dir.join("copy.fcs");
    let original = FcsFile::open(fixture(SAMPLE)).unwrap();
    let parameters: Vec<WriteParameter> = (0..original.parameters().len())
        .map(|at| {
            let range = original
                .parameter_keyword(at, "R")
                .unwrap()
                .unwrap()
                .trim()
                .parse()
                .unwrap();
            WriteParameter::new(original.parameters()[at].name.clone(), range)
        })
        .collect();
    let columns: Vec<Vec<f32>> = (0..parameters.len())
        .map(|at| original.read_column(at).unwrap())
        .collect();
    let keywords = vec![(
        "$CYT".to_owned(),
        original.keyword("$CYT").unwrap().unwrap_or_default().into_owned(),
    )];
    let mut writer = FcsWriter::new(
        fs::File::create(&copy).unwrap(),
        &parameters,
        original.event_count(),
        &keywords,
    )
    .unwrap();
    for event in 0..original.event_count() as usize {
        let row: Vec<f32> = columns.iter().map(|column| column[event]).collect();
        writer.write_event(&row).unwrap();
    }
    writer.finish().unwrap();
    let session = Session::new(SessionConfig::under(dir.join("app")));
    call(
        &session,
        "workspace.create",
        json!({ "path": dir.join("w.flowgo") }),
    );
    let report = call(
        &session,
        "samples.add",
        json!({ "paths": [fixture(SAMPLE), copy] }),
    );
    let first = report["added"][0].as_u64().unwrap_or_else(|| panic!("{report}"));
    let second = report["added"][1].as_u64().unwrap_or_else(|| panic!("{report}"));
    // The first parameter on a linear scale that is not Time.
    let x = call(&session, "scales.list", json!({ "sample": first }))
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["scale"]["type"] == "linear" && row["name"] != "Time")
        .map(|row| row["index"].as_u64().unwrap() as usize)
        .unwrap();
    let mut sorted: Vec<f32> = original.read_column(x).unwrap();
    sorted.sort_by(f32::total_cmp);
    // Gates snap to FlowJo's 256-step grid, so the split is well above
    // the first step.
    let split = f64::from(sorted[sorted.len() * 19 / 20]).max(4096.0);
    let gate = call(
        &session,
        "gates.add",
        json!({ "sample": first, "name": "Bright", "gate": { "type": "range", "x": x, "range": { "min": split } } }),
    );
    let bright = gate["ids"][0].as_u64().unwrap();
    call(&session, "gates.copy", json!({ "from": first, "to": [second] }));
    (session, dir, first, second, bright)
}

fn count(session: &Session, sample: u64, name: &str) -> u64 {
    call(session, "gates.tree", json!({ "sample": sample }))["populations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == name)
        .map(|row| row["count"].as_u64().unwrap())
        .unwrap()
}

#[test]
fn population_as_fcs() {
    let (s, dir, first, _, bright) = workspace("fcs");
    let expected = count(&s, first, "Bright");
    let original = FcsFile::open(fixture(SAMPLE)).unwrap();
    assert!(
        expected > 0 && expected < original.event_count(),
        "{expected} of {}",
        original.event_count()
    );

    let out = dir.join("bright");
    let report = call(
        &s,
        "events.export",
        json!({ "sample": first, "population": bright, "format": "fcs", "path": out }),
    );
    let path = PathBuf::from(report["files"][0]["path"].as_str().unwrap());
    assert_eq!(path.extension().unwrap(), "fcs");
    assert_eq!(report["files"][0]["events"], expected);
    assert!(!dir.join("bright.fcs.part").exists());

    let file = FcsFile::open(&path).unwrap();
    assert!(file.warnings().is_empty(), "{:?}", file.warnings());
    assert_eq!(file.event_count(), expected);
    assert_eq!(file.parameters().len(), original.parameters().len());
    for (written, source) in file.parameters().iter().zip(original.parameters()) {
        assert_eq!(written.name, source.name);
    }
    assert_eq!(
        file.keyword("FLOWGO POPULATION").unwrap().as_deref(),
        Some("Bright")
    );
    assert_eq!(file.keyword("$CYT").unwrap(), original.keyword("$CYT").unwrap());

    // The events are the source's own, in order.
    let source: Vec<f32> = original.read_column(0).unwrap();
    let written: Vec<f32> = file.read_column(0).unwrap();
    let mut rest = source.iter();
    for value in &written {
        assert!(rest.any(|v| v == value), "{value} is not in order in the source");
    }
}

#[test]
fn every_event_as_csv_with_chosen_parameters() {
    let (s, dir, first, _, _) = workspace("csv");
    let original = FcsFile::open(fixture(SAMPLE)).unwrap();
    let names: Vec<String> = original
        .parameters()
        .iter()
        .take(2)
        .map(|p| p.name.clone())
        .collect();
    let out = dir.join("all.csv");
    let report = call(
        &s,
        "events.export",
        json!({ "sample": first, "format": "csv", "parameters": names, "path": out }),
    );
    assert_eq!(report["files"][0]["events"], original.event_count());
    let text = fs::read_to_string(&out).unwrap();
    let mut lines = text.lines();
    assert_eq!(lines.next().unwrap(), names.join(","));
    let first_column: Vec<f32> = original.read_column(0).unwrap();
    let rows: Vec<&str> = lines.collect();
    assert_eq!(rows.len() as u64, original.event_count());
    let value: f32 = rows[0].split(',').next().unwrap().parse().unwrap();
    assert_eq!(value, first_column[0]);
}

#[test]
fn concatenated_and_downsampled() {
    let (s, dir, first, second, bright) = workspace("concat");
    let expected = count(&s, first, "Bright");
    assert_eq!(count(&s, second, "Bright"), expected);
    let cap = expected / 3;

    let out = dir.join("both.fcs");
    let report = call(
        &s,
        "events.export",
        json!({ "sample": first, "population": bright, "samples": [first, second], "format": "fcs",
                "concatenate": true, "downsample": cap, "path": out }),
    );
    assert_eq!(report["files"].as_array().unwrap().len(), 1);
    assert_eq!(report["files"][0]["events"], cap * 2);
    let file = FcsFile::open(&out).unwrap();
    assert_eq!(file.event_count(), cap * 2);
    let last = file.parameters().len() - 1;
    assert_eq!(file.parameters()[last].name, "SampleID");
    let ids: Vec<f32> = file.read_column(last).unwrap();
    assert_eq!(ids.iter().filter(|id| **id == 1.0).count() as u64, cap);
    assert_eq!(ids.iter().filter(|id| **id == 2.0).count() as u64, cap);

    // The same export twice picks the same events.
    let again = dir.join("again.fcs");
    call(
        &s,
        "events.export",
        json!({ "sample": first, "population": bright, "samples": [first, second], "format": "fcs",
                "concatenate": true, "downsample": cap, "path": again }),
    );
    let a: Vec<f32> = file.read_column(0).unwrap();
    let b: Vec<f32> = FcsFile::open(&again).unwrap().read_column(0).unwrap();
    assert_eq!(a, b);
}

#[test]
fn one_file_per_sample_in_a_folder() {
    let (s, dir, first, second, bright) = workspace("folder");
    let folder = dir.join("out");
    let report = call(
        &s,
        "events.export",
        json!({ "sample": first, "population": bright, "samples": [first, second], "format": "csv", "path": folder }),
    );
    let files = report["files"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    let names: Vec<String> = files
        .iter()
        .map(|f| {
            Path::new(f["path"].as_str().unwrap())
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert!(names.iter().all(|n| n.ends_with("_Bright.csv")), "{names:?}");
    assert_ne!(names[0], names[1]);
}

#[test]
fn samples_without_the_population_are_named() {
    let (s, dir, first, second, bright) = workspace("missing");
    call(
        &s,
        "gates.remove",
        json!({ "sample": second, "ids": [count_id(&s, second)] }),
    );
    let report = call(
        &s,
        "events.export",
        json!({ "sample": first, "population": bright, "samples": [first, second], "format": "fcs",
                "concatenate": true, "path": dir.join("one.fcs") }),
    );
    assert_eq!(report["warnings"].as_array().unwrap().len(), 1);
    assert_eq!(
        refused(
            &s,
            "events.export",
            json!({ "sample": first, "population": bright, "samples": [second], "format": "fcs", "path": dir.join("none.fcs") })
        ),
        "not_found"
    );
    assert_eq!(
        refused(
            &s,
            "events.export",
            json!({ "sample": first, "format": "fcs", "downsample": 0, "path": dir.join("x.fcs") })
        ),
        "invalid"
    );
}

fn count_id(session: &Session, sample: u64) -> u64 {
    call(session, "gates.tree", json!({ "sample": sample }))["populations"][0]["id"]
        .as_u64()
        .unwrap()
}
