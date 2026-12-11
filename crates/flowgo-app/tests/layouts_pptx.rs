//! Layouts written as PowerPoint decks through the interface's commands.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use serde_json::{Value, json};

const SAMPLE: &str = "fortessa_fcs3.0_float_be.fcs";

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../flowgo-fcs/tests/data/public")
        .join(SAMPLE)
}

fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "flowgo-layouts-pptx-{name}-{}-{}",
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

/// The public file again as another data set: one bit of its last value is
/// flipped.
fn variant(dir: &Path, name: &str, bit: u8) -> PathBuf {
    let mut bytes = fs::read(fixture()).unwrap();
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

/// A workspace with three samples; their ids and two parameter names.
fn workspace(name: &str) -> (PathBuf, Session, Vec<u64>, [String; 2]) {
    let dir = scratch(name);
    let session = Session::new(SessionConfig::under(dir.join("app")));
    call(
        &session,
        "workspace.create",
        json!({ "path": dir.join("w.flowgo") }),
    );
    let paths = [
        variant(&dir, "a.fcs", 1),
        variant(&dir, "b.fcs", 2),
        variant(&dir, "c.fcs", 4),
    ];
    call(&session, "samples.add", json!({ "paths": paths }));
    let ids: Vec<u64> = call(&session, "samples.list", json!({}))
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_u64().unwrap())
        .collect();
    assert_eq!(ids.len(), 3);
    let scales = call(&session, "scales.list", json!({ "sample": ids[0] }));
    let names = [
        scales[0]["name"].as_str().unwrap().to_owned(),
        scales[1]["name"].as_str().unwrap().to_owned(),
    ];
    (dir, session, ids, names)
}

/// How many times `needle` occurs in `file`. The deck's parts are stored,
/// not compressed, so their text can be found in the file as it is.
fn count(file: &[u8], needle: &str) -> usize {
    file.windows(needle.len())
        .filter(|w| *w == needle.as_bytes())
        .count()
}

#[test]
fn a_layout_and_a_batch_export_as_powerpoint() {
    let (dir, s, ids, names) = workspace("deck");
    let group = call(&s, "groups.create", json!({ "name": "Plate", "samples": ids }))["ids"][0]
        .as_u64()
        .unwrap();
    let id = call(&s, "layouts.create", json!({ "name": "Page" }))["ids"][0]
        .as_u64()
        .unwrap();
    call(
        &s,
        "layouts.update",
        json!({ "id": id, "layout": {
            "name": "Page",
            "items": [{
                "id": 1, "kind": "plot", "x": 72.0, "y": 72.0, "width": 200.0, "height": 160.0,
                "x_param": names[0], "y_param": null, "y_mode": "modal", "legend": true,
                "layers": [{ "sample": ids[0], "color": "#3b6fd4" }],
            }],
        } }),
    );

    // One layout: a deck of one slide the size of the page.
    let report = call(
        &s,
        "layouts.export",
        json!({ "id": id, "path": dir.join("page.PPTX"), "dpi": 72 }),
    );
    let written = PathBuf::from(report["path"].as_str().unwrap());
    assert_eq!(written, dir.join("page.PPTX"));
    assert_eq!(
        (report["width"].as_u64(), report["height"].as_u64()),
        (Some(612), Some(792))
    );
    let file = fs::read(&written).unwrap();
    assert_eq!(file.len() as u64, report["bytes"].as_u64().unwrap());
    assert_eq!(&file[..4], b"PK\x03\x04");
    assert_eq!(count(&file, "<p:sldId "), 1);
    assert_eq!(count(&file, r#"<p:sldSz cx="7772400" cy="10058400"/>"#), 1);
    assert!(!dir.join("page.PPTX.part").exists());

    // A batch: one deck, a slide per sample, named for its sample.
    let report = call(
        &s,
        "layouts.batch",
        json!({ "id": id, "group": group, "path": dir.join("plate.pptx"), "dpi": 72 }),
    );
    let files = report["files"].as_array().unwrap();
    assert_eq!(files.len(), 1, "{report}");
    assert_eq!(report["samples"], 3);
    let file = fs::read(files[0]["path"].as_str().unwrap()).unwrap();
    assert_eq!(file.len() as u64, files[0]["bytes"].as_u64().unwrap());
    assert_eq!(count(&file, "<p:sldId "), 3);
    for name in ["a.fcs", "b.fcs", "c.fcs"] {
        assert_eq!(count(&file, &format!("descr=\"{name}\"")), 1, "{name}");
    }
    assert!(!dir.join("plate-1-a.pptx").exists());

    // A grid: a slide per sheet of tiles.
    let report = call(
        &s,
        "layouts.batch",
        json!({ "id": id, "group": group, "path": dir.join("grid.pptx"), "dpi": 72, "arrange": "grid", "columns": 3 }),
    );
    let file = fs::read(report["files"][0]["path"].as_str().unwrap()).unwrap();
    assert_eq!(count(&file, "<p:sldId "), 1);
    assert_eq!(count(&file, r#"descr="Sheet 1""#), 1);

    // A folder that does not exist: an error, and nothing left behind.
    assert!(
        dispatch(
            &s,
            "layouts.export",
            json!({ "id": id, "path": dir.join("none/page.pptx") })
        )
        .is_err()
    );
    assert!(!dir.join("none").exists());
}
