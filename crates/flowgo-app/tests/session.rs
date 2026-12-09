//! Drives a session the way the interface does, on the public FCS files.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use flowgo_fcs::FcsFile;
use serde_json::{Value, json};

/// The public FCS files of the reader's tests.
fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../flowgo-fcs/tests/data/public")
}

fn fixture(name: &str) -> PathBuf {
    fixtures().join(name)
}

/// A fresh, empty folder.
fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "flowgo-app-{name}-{}-{}",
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

/// Sends a command that answers in JSON.
fn call(session: &Session, command: &str, arguments: Value) -> Value {
    match dispatch(session, command, arguments) {
        Ok(Reply::Json(value)) => value,
        other => panic!("{command} gave {other:?}"),
    }
}

/// Sends a command that must fail and returns the error's code.
fn code(session: &Session, command: &str, arguments: Value) -> &'static str {
    match dispatch(session, command, arguments) {
        Err(error) => {
            assert!(error.message.ends_with('.'), "not a sentence: {}", error.message);
            error.code
        }
        Ok(reply) => panic!("{command} should fail, gave {reply:?}"),
    }
}

fn names(session: &Session) -> Vec<String> {
    call(session, "samples.list", Value::Null)
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["name"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn a_new_workspace_is_empty_and_is_never_replaced() {
    let dir = scratch("create");
    let s = session(&dir);
    let path = dir.join("Experiment 1.flowgo");

    assert_eq!(code(&s, "samples.list", Value::Null), "no_workspace");
    let state = call(&s, "workspace.create", json!({ "path": path }));
    assert_eq!(state["open"], true);
    assert_eq!(state["name"], "Experiment 1");
    assert_eq!(state["samples"], 0);
    assert_eq!(state["undo"], Value::Null);
    assert!(names(&s).is_empty());

    // Creating over an existing workspace is refused, and it stays open.
    assert_eq!(code(&s, "workspace.create", json!({ "path": path })), "exists");
    assert_eq!(call(&s, "workspace.state", Value::Null)["open"], true);

    assert_eq!(call(&s, "workspace.close", Value::Null)["open"], false);
    assert_eq!(code(&s, "history.undo", Value::Null), "no_workspace");
}

#[test]
fn adding_a_folder_is_one_step_that_undo_takes_back() {
    let dir = scratch("add");
    let s = session(&dir);
    call(&s, "workspace.create", json!({ "path": dir.join("w.flowgo") }));

    let report = call(&s, "samples.add", json!({ "paths": [fixtures()] }));
    let added = report["added"].as_array().unwrap().len();
    assert!(added >= 5, "{report}");
    assert_eq!(report["state"]["samples"], added);
    assert_eq!(report["state"]["undo"], format!("Add {added} samples"));
    assert_eq!(report["state"]["redo"], Value::Null);

    // The list is in the order of the files' names, and each row carries
    // what the list shows.
    let rows = call(&s, "samples.list", Value::Null);
    let rows = rows.as_array().unwrap();
    let listed: Vec<&str> = rows.iter().map(|r| r["name"].as_str().unwrap()).collect();
    let mut sorted = listed.clone();
    sorted.sort_unstable();
    assert_eq!(listed, sorted);
    let fortessa = rows
        .iter()
        .find(|r| r["name"] == "fortessa_fcs3.0_float_be.fcs")
        .unwrap();
    assert_eq!(fortessa["missing"], false);
    let file = FcsFile::open(fixture("fortessa_fcs3.0_float_be.fcs")).unwrap();
    assert_eq!(fortessa["events"], file.event_count());
    assert_eq!(fortessa["parameters"], file.parameters().len());
    let panel = call(&s, "panel.get", json!({ "id": fortessa["panel"] }));
    assert_eq!(panel["parameters"][0]["name"], file.parameters()[0].name);

    // Adding the same files again changes nothing and makes no step.
    let revision = report["state"]["revision"].clone();
    let again = call(&s, "samples.add", json!({ "paths": [fixtures()] }));
    assert!(again["added"].as_array().unwrap().is_empty());
    assert!(again["skipped"].as_array().unwrap().len() >= added);
    assert_eq!(again["state"]["revision"], revision);

    let undone = call(&s, "history.undo", Value::Null);
    assert_eq!(undone["done"], true);
    assert_eq!(undone["state"]["samples"], 0);
    assert_eq!(undone["state"]["redo"], format!("Add {added} samples"));
    assert!(names(&s).is_empty());
    // Nothing more to undo: not an error, just nothing done.
    assert_eq!(call(&s, "history.undo", Value::Null)["done"], false);

    let redone = call(&s, "history.redo", Value::Null);
    assert_eq!(redone["state"]["samples"], added);
    assert_eq!(names(&s), listed);
    assert_eq!(call(&s, "history.redo", Value::Null)["done"], false);
}

#[test]
fn files_that_cannot_be_read_are_reported_and_the_rest_are_added() {
    let dir = scratch("skip");
    let s = session(&dir);
    call(&s, "workspace.create", json!({ "path": dir.join("w.flowgo") }));

    let data = dir.join("data");
    fs::create_dir_all(data.join("plate 2")).unwrap();
    fs::copy(fixture("cyflow_cube8_fcs3.0_int16.fcs"), data.join("a.fcs")).unwrap();
    // The same content under another name, in a folder below.
    fs::copy(
        fixture("cyflow_cube8_fcs3.0_int16.fcs"),
        data.join("plate 2/copy.FCS"),
    )
    .unwrap();
    fs::write(data.join("broken.fcs"), b"not an FCS file").unwrap();
    fs::write(data.join("notes.txt"), b"ignored").unwrap();

    let report = call(
        &s,
        "samples.add",
        json!({ "paths": [data, dir.join("missing.fcs")] }),
    );
    assert_eq!(report["added"].as_array().unwrap().len(), 1, "{report}");
    assert_eq!(names(&s), ["a.fcs"]);
    let skipped: Vec<(String, String)> = report["skipped"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            let path = Path::new(entry["path"].as_str().unwrap());
            (
                path.file_name().unwrap().to_string_lossy().into_owned(),
                entry["reason"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    let reason = |name: &str| &skipped.iter().find(|(n, _)| n == name).unwrap().1;
    assert_eq!(skipped.len(), 3, "{skipped:?}");
    assert!(reason("copy.FCS").contains("already in the workspace"));
    assert!(reason("broken.fcs").contains("could not be read"));
    assert!(reason("missing.fcs").contains("could not be opened"));
}

#[test]
fn a_workspace_reopens_with_its_samples_and_its_undo_history() {
    let dir = scratch("reopen");
    let path = dir.join("w.flowgo");
    let before = {
        let s = session(&dir);
        call(&s, "workspace.create", json!({ "path": path }));
        call(
            &s,
            "samples.add",
            json!({ "paths": [fixture("facscalibur_fcs2.0_int16.fcs"), fixture("cytek_xp5_fcs3.0_int24.fcs")] }),
        );
        let rows = call(&s, "samples.list", Value::Null);
        let first = rows[0]["id"].as_u64().unwrap();
        let removed = call(&s, "samples.remove", json!({ "ids": [first] }));
        assert_eq!(removed["label"], "Remove sample facscalibur_fcs2.0_int16.fcs");
        // The session is dropped without closing, as when FlowGo is killed.
        names(&s)
    };
    assert_eq!(before, ["cytek_xp5_fcs3.0_int24.fcs"]);

    let s = session(&dir);
    let state = call(&s, "workspace.open", json!({ "path": path }));
    assert_eq!(state["samples"], 1);
    assert_eq!(state["undo"], "Remove sample facscalibur_fcs2.0_int16.fcs");
    assert_eq!(names(&s), before);

    // The history of the earlier run is still there.
    call(&s, "history.undo", Value::Null);
    assert_eq!(names(&s).len(), 2);
    call(&s, "history.undo", Value::Null);
    assert!(names(&s).is_empty());
    let history = call(&s, "history.list", json!({ "limit": 10 }));
    let labels: Vec<&str> = history
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["label"].as_str().unwrap())
        .collect();
    assert_eq!(
        labels,
        ["Remove sample facscalibur_fcs2.0_int16.fcs", "Add 2 samples"]
    );
    assert!(history.as_array().unwrap().iter().all(|h| h["undone"] == true));

    // The recent list names the workspace once, however often it is opened.
    let info = call(&s, "app.info", Value::Null);
    assert_eq!(info["recent"].as_array().unwrap().len(), 1);
    assert_eq!(info["recent"][0]["name"], "w");
    assert_eq!(info["recent"][0]["exists"], true);
    assert_eq!(info["state"]["open"], true);
    let left = call(&s, "recent.forget", json!({ "path": path }));
    assert!(left.as_array().unwrap().is_empty());
}

#[test]
fn opening_something_else_fails_and_keeps_the_open_workspace() {
    let dir = scratch("open");
    let s = session(&dir);
    let path = dir.join("w.flowgo");
    call(&s, "workspace.create", json!({ "path": path }));

    assert_eq!(
        code(
            &s,
            "workspace.open",
            json!({ "path": dir.join("nothing.flowgo") })
        ),
        "not_found"
    );
    let stranger = fixture("cyflow_cube8_fcs3.0_int16.fcs");
    let size = fs::metadata(&stranger).unwrap().len();
    assert_eq!(
        code(&s, "workspace.open", json!({ "path": stranger })),
        "not_a_workspace"
    );
    assert_eq!(fs::metadata(&stranger).unwrap().len(), size);

    let state = call(&s, "workspace.state", Value::Null);
    assert_eq!(state["open"], true);
    assert_eq!(state["name"], "w");

    assert_eq!(code(&s, "no.such.command", Value::Null), "invalid");
    assert_eq!(code(&s, "workspace.open", json!({})), "invalid");
    assert_eq!(code(&s, "samples.remove", json!({ "ids": "all" })), "invalid");
}

#[test]
fn a_density_frame_counts_every_event_once() {
    let dir = scratch("density");
    let s = session(&dir);
    call(&s, "workspace.create", json!({ "path": dir.join("w.flowgo") }));
    let name = "fortessa_fcs3.0_float_be.fcs";
    let report = call(&s, "samples.add", json!({ "paths": [fixture(name)] }));
    let id = report["added"][0].as_u64().unwrap();

    let bins = 64usize;
    let reply = dispatch(
        &s,
        "plot.density",
        json!({ "sample": id, "x": 0, "y": 1, "bins": bins }),
    )
    .unwrap();
    let Reply::Frame(frame) = reply else {
        panic!("not a frame")
    };
    let file = FcsFile::open(fixture(name)).unwrap();
    let xs: Vec<f64> = file.read_column(0).unwrap();
    let ys: Vec<f64> = file.read_column(1).unwrap();

    let header = &frame.header;
    assert_eq!(header["kind"], "density");
    assert_eq!(header["bins"], json!([bins, bins]));
    assert_eq!(header["events"], xs.len());
    assert_eq!(header["x"]["name"], file.parameters()[0].name);
    assert_eq!(header["y"]["name"], file.parameters()[1].name);
    assert_eq!(header["x"]["scale"], "linear");

    // The same grid, counted here from the file itself.
    let axis = |a: &Value| (a["min"].as_f64().unwrap(), a["max"].as_f64().unwrap());
    let (x_min, x_max) = axis(&header["x"]);
    let (y_min, y_max) = axis(&header["y"]);
    let mut expected = vec![0u32; bins * bins];
    let mut outside = 0u64;
    for (x, y) in xs.iter().zip(&ys) {
        // An event beyond an axis is counted in the bin at that edge.
        outside += u64::from(!((x_min..=x_max).contains(x) && (y_min..=y_max).contains(y)));
        let col = (((x - x_min) / (x_max - x_min) * bins as f64) as usize).min(bins - 1);
        let row = (((y - y_min) / (y_max - y_min) * bins as f64) as usize).min(bins - 1);
        expected[row * bins + col] += 1;
    }
    let counts: Vec<u32> = frame
        .data
        .chunks_exact(4)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
        .collect();
    assert_eq!(counts, expected);
    assert_eq!(header["shown"], xs.len());
    assert_eq!(header["clipped"], outside);
    // The axes leave out at most the extreme 0.1% at each end of each one.
    assert!(
        outside as f64 <= xs.len() as f64 * 0.004,
        "{outside} of {}",
        xs.len()
    );
    assert_eq!(header["peak"], *expected.iter().max().unwrap());

    // The plot went through the cache, inside the budget.
    let memory = call(&s, "memory.stats", Value::Null);
    assert!(memory["peak"].as_u64().unwrap() > 0);
    assert!(memory["peak"].as_u64().unwrap() <= memory["limit"].as_u64().unwrap());

    assert_eq!(
        code(&s, "plot.density", json!({ "sample": id, "x": 0, "y": 999 })),
        "invalid"
    );
    assert_eq!(
        code(
            &s,
            "plot.density",
            json!({ "sample": id, "x": 0, "y": 1, "bins": 4 })
        ),
        "invalid"
    );
    assert_eq!(
        code(&s, "plot.density", json!({ "sample": id + 100, "x": 0, "y": 1 })),
        "not_found"
    );
}

#[test]
fn a_sample_whose_file_is_gone_is_flagged_and_stays_in_the_workspace() {
    let dir = scratch("missing");
    let s = session(&dir);
    call(&s, "workspace.create", json!({ "path": dir.join("w.flowgo") }));
    let copy = dir.join("moved-later.fcs");
    fs::copy(fixture("cyflow_cube8_fcs3.0_int16.fcs"), &copy).unwrap();
    let report = call(&s, "samples.add", json!({ "paths": [copy] }));
    let id = report["added"][0].as_u64().unwrap();

    fs::remove_file(&copy).unwrap();
    let rows = call(&s, "samples.list", Value::Null);
    assert_eq!(rows[0]["missing"], true);
    assert_eq!(
        code(&s, "plot.density", json!({ "sample": id, "x": 0, "y": 1 })),
        "not_found"
    );
}

#[test]
fn a_second_window_on_the_same_workspace_is_noticed() {
    let dir = scratch("two");
    let path = dir.join("w.flowgo");
    let first = session(&dir);
    call(&first, "workspace.create", json!({ "path": path }));
    let second = Session::new(SessionConfig::under(dir.join("app2")));
    call(&second, "workspace.open", json!({ "path": path }));

    call(
        &first,
        "samples.add",
        json!({ "paths": [fixture("cyflow_cube8_fcs3.0_int16.fcs")] }),
    );
    // The second window's copy is stale. Its next step is refused once, and
    // it then holds what is in the file.
    assert_eq!(code(&second, "history.undo", Value::Null), "changed_elsewhere");
    assert_eq!(names(&second), ["cyflow_cube8_fcs3.0_int16.fcs"]);
    assert_eq!(call(&second, "history.undo", Value::Null)["done"], true);
    assert!(names(&second).is_empty());
}
