//! Gating-ML 2.0 export and import through the app's commands.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use flowgo_fcs::FcsFile;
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

fn folder(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "flowgo-gatingml-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A new workspace in `dir` with the sample in it, and the sample's id.
fn workspace(dir: &Path, name: &str) -> (Session, u64) {
    let session = Session::new(SessionConfig::under(dir.join(format!("app-{name}"))));
    call(
        &session,
        "workspace.create",
        json!({ "path": dir.join(format!("{name}.flowgo")) }),
    );
    let report = call(&session, "samples.add", json!({ "paths": [fixture(SAMPLE)] }));
    let id = report["added"][0].as_u64().unwrap_or_else(|| panic!("{report}"));
    (session, id)
}

fn counts(session: &Session, sample: u64) -> BTreeMap<String, u64> {
    call(session, "gates.tree", json!({ "sample": sample }))["populations"]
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
}

fn quantile(column: &[f32], share: f64) -> f64 {
    let mut sorted = column.to_vec();
    sorted.sort_by(f32::total_cmp);
    f64::from(sorted[((sorted.len() - 1) as f64 * share) as usize])
}

#[test]
fn a_gating_tree_goes_out_and_comes_back_with_the_same_counts() {
    let dir = folder("round");
    let (first, id) = workspace(&dir, "first");
    let file = FcsFile::open(fixture(SAMPLE)).unwrap();
    // Two linear parameters that are not Time.
    let linear: Vec<usize> = call(&first, "scales.list", json!({ "sample": id }))
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["scale"]["type"] == "linear" && row["name"] != "Time")
        .map(|row| row["index"].as_u64().unwrap() as usize)
        .take(2)
        .collect();
    let (x, y) = (linear[0], linear[1]);
    let (cx, cy) = (file.read_column(x).unwrap(), file.read_column(y).unwrap());
    let (x0, x1) = (quantile(&cx, 0.1), quantile(&cx, 0.8));
    let (y0, y1) = (quantile(&cy, 0.1), quantile(&cy, 0.8));
    let cells = call(
        &first,
        "gates.add",
        json!({ "sample": id, "name": "Cells", "gate": { "type": "polygon", "x": x, "y": y,
            "vertices": [[x0, y0], [x1, y0], [x1, y1], [x0, y1]] } }),
    )["ids"][0]
        .as_u64()
        .unwrap();
    call(
        &first,
        "gates.add",
        json!({ "sample": id, "name": "Bright", "parent": cells,
            "gate": { "type": "range", "x": x, "range": { "min": quantile(&cx, 0.5) } } }),
    );
    let before = counts(&first, id);
    assert_eq!(before.len(), 2);

    let path = dir.join("tree");
    let exported = call(&first, "gatingml.export", json!({ "sample": id, "path": path }));
    assert_eq!(exported["populations"], 2, "{exported}");
    assert_eq!(exported["left_out"], json!([]));
    let written = dir.join("tree.xml");
    assert!(fs::read_to_string(&written).unwrap().contains("Gating-ML"));

    // Into another workspace with the same file, as one step of undo.
    let (second, other) = workspace(&dir, "second");
    let imported = call(
        &second,
        "gatingml.import",
        json!({ "path": written, "samples": [other] }),
    );
    assert_eq!(imported["populations"], 2, "{imported}");
    assert_eq!(imported["state"]["undo"], "Import Gating-ML tree.xml");
    assert_eq!(counts(&second, other), before);
    call(&second, "history.undo", json!({}));
    assert!(counts(&second, other).is_empty());
}

#[test]
fn nothing_to_export_and_unreadable_files_are_refused() {
    let dir = folder("refused");
    let (session, id) = workspace(&dir, "w");
    assert_eq!(
        refused(
            &session,
            "gatingml.export",
            json!({ "sample": id, "path": dir.join("x.xml") })
        ),
        "invalid"
    );
    let junk = dir.join("junk.xml");
    fs::write(&junk, "<not-gating/>").unwrap();
    let code = refused(
        &session,
        "gatingml.import",
        json!({ "path": junk, "samples": [id] }),
    );
    assert!(code == "unreadable" || code == "invalid", "{code}");
    assert_eq!(
        refused(
            &session,
            "gatingml.import",
            json!({ "path": junk, "samples": [] })
        ),
        "invalid"
    );
}
