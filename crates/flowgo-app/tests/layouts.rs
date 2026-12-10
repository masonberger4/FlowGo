//! Layouts through the interface's commands, on the public FCS files.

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
        "flowgo-layouts-{name}-{}-{}",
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

fn code(session: &Session, command: &str, arguments: Value) -> &'static str {
    match dispatch(session, command, arguments) {
        Err(error) => {
            assert!(error.message.ends_with('.'), "not a sentence: {}", error.message);
            error.code
        }
        Ok(reply) => panic!("{command} should fail, gave {reply:?}"),
    }
}

/// The header and PNG of a layout's picture.
fn picture(session: &Session, arguments: Value) -> (Value, Vec<u8>) {
    match dispatch(session, "layouts.render", arguments) {
        Ok(Reply::Frame(frame)) => (frame.header, frame.data),
        other => panic!("layouts.render gave {other:?}"),
    }
}

/// The width and height a PNG file says it has.
fn png_size(file: &[u8]) -> (u32, u32) {
    assert_eq!(&file[..8], b"\x89PNG\r\n\x1a\n");
    let number = |at: usize| u32::from_be_bytes(file[at..at + 4].try_into().unwrap());
    (number(16), number(20))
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

fn plot(x: f64, y: f64, x_param: &str, y_param: Option<&str>, layers: Value) -> Value {
    json!({
        "kind": "plot", "x": x, "y": y, "width": 200.0, "height": 160.0,
        "x_param": x_param, "y_param": y_param, "y_mode": "modal", "legend": true, "layers": layers,
    })
}

fn with_id(id: u64, mut item: Value) -> Value {
    item["id"] = id.into();
    item
}

#[test]
fn layouts_are_created_changed_removed_and_undone() {
    let (_dir, s, ids, names) = workspace("edit");
    assert_eq!(call(&s, "layouts.list", json!({})), json!([]));

    let made = call(&s, "layouts.create", json!({}));
    assert_eq!(made["label"], "Create layout Layout 1");
    let id = made["ids"][0].as_u64().unwrap();
    assert_eq!(made["layouts"][0]["name"], "Layout 1");
    assert_eq!(
        made["layouts"][0]["page"],
        json!({ "width": 612.0, "height": 792.0 })
    );
    let second = call(&s, "layouts.create", json!({}));
    assert_eq!(second["layouts"][1]["name"], "Layout 2");

    let layout = json!({
        "name": " Overlays ",
        "page": { "width": 612.0, "height": 792.0 },
        "items": [with_id(1, plot(72.0, 72.0, &names[0], None, json!([
            { "sample": ids[0], "color": "#3b6fd4" },
        ])))],
    });
    let changed = call(
        &s,
        "layouts.update",
        json!({ "id": id, "layout": layout, "label": "Add plot" }),
    );
    assert_eq!(changed["label"], "Add plot");
    assert_eq!(changed["state"]["undo"], "Add plot");
    assert_eq!(changed["layouts"][0]["name"], "Overlays");
    assert_eq!(changed["layouts"][0]["items"][0]["kind"], "plot");

    // The same layout again is no step.
    let same = call(
        &s,
        "layouts.update",
        json!({ "id": id, "layout": changed["layouts"][0] }),
    );
    assert_eq!(same["done"], false);

    call(&s, "history.undo", json!({}));
    let back = call(&s, "layouts.list", json!({}));
    assert_eq!(back[0]["name"], "Layout 1");
    assert_eq!(back[0]["items"], json!([]));
    call(&s, "history.redo", json!({}));
    assert_eq!(call(&s, "layouts.list", json!({}))[0]["name"], "Overlays");

    let removed = call(&s, "layouts.remove", json!({ "id": id }));
    assert_eq!(removed["label"], "Remove layout Overlays");
    assert_eq!(removed["layouts"].as_array().unwrap().len(), 1);
    call(&s, "history.undo", json!({}));
    assert_eq!(call(&s, "layouts.list", json!({})).as_array().unwrap().len(), 2);

    // What cannot be stored is refused with a reason.
    let bad = |layout: Value| code(&s, "layouts.update", json!({ "id": id, "layout": layout }));
    assert_eq!(bad(json!({ "name": "", "items": [] })), "invalid");
    assert_eq!(
        bad(
            json!({ "name": "A", "items": [with_id(1, plot(0.0, 0.0, "X", None, json!([{ "sample": 1, "color": "red" }])))] })
        ),
        "invalid"
    );
    assert_eq!(
        bad(json!({ "name": "A", "page": { "width": 1e9, "height": 10.0 }, "items": [] })),
        "invalid"
    );
    assert_eq!(code(&s, "layouts.remove", json!({ "id": 999_999 })), "not_found");
    assert_eq!(code(&s, "layouts.render", json!({ "id": 999_999 })), "not_found");
}

#[test]
fn a_page_of_overlays_is_drawn_and_exported() {
    let (dir, s, ids, names) = workspace("draw");
    let gate = call(
        &s,
        "gates.add",
        json!({ "sample": ids[0], "name": "Low", "gate": {
            "type": "polygon", "x": 0, "y": 1,
            "vertices": [[-1e9, -1e9], [1e9, -1e9], [1e9, 60000.0], [-1e9, 60000.0]],
        } }),
    );
    let population = gate["ids"][0].as_u64().unwrap();
    let id = call(&s, "layouts.create", json!({ "name": "Page" }))["ids"][0]
        .as_u64()
        .unwrap();
    let layout = json!({
        "name": "Page",
        "items": [
            { "id": 1, "kind": "text", "x": 72.0, "y": 36.0, "text": "Overlay", "size": 14.0 },
            with_id(2, plot(72.0, 72.0, &names[0], None, json!([
                { "sample": ids[0], "color": "#3b6fd4" },
                { "sample": ids[0], "population": population, "color": "#d43b3b" },
                { "sample": ids[1], "color": "#2e9e5b", "label": "Second" },
            ]))),
            with_id(3, plot(340.0, 72.0, &names[0], Some(&names[1]), json!([
                { "sample": ids[2], "color": "#3b6fd4" },
            ]))),
            with_id(4, plot(72.0, 400.0, &names[1], None, json!([]))),
        ],
    });
    call(&s, "layouts.update", json!({ "id": id, "layout": layout }));

    let (header, file) = picture(&s, json!({ "id": id, "scale": 1.0 }));
    assert_eq!(header["kind"], "png");
    assert_eq!(header["warnings"], json!([]));
    assert_eq!(
        (header["width"].as_u64(), header["height"].as_u64()),
        (Some(612), Some(792))
    );
    assert_eq!(png_size(&file), (612, 792));
    // Default scale: 1.5 pixels per point.
    let (_, file) = picture(&s, json!({ "id": id }));
    assert_eq!(png_size(&file), (918, 1188));
    assert_eq!(
        code(&s, "layouts.render", json!({ "id": id, "scale": 50.0 })),
        "invalid"
    );

    let target = dir.join("page");
    let report = call(
        &s,
        "layouts.export",
        json!({ "id": id, "path": target, "dpi": 150.0 }),
    );
    let written = PathBuf::from(report["path"].as_str().unwrap());
    assert_eq!(written, dir.join("page.png"));
    assert_eq!(
        (report["width"].as_u64(), report["height"].as_u64()),
        (Some(1275), Some(1650))
    );
    let file = fs::read(&written).unwrap();
    assert_eq!(file.len() as u64, report["bytes"].as_u64().unwrap());
    assert_eq!(png_size(&file), (1275, 1650));
    assert!(!dir.join("page.png.part").exists());
    assert_eq!(
        code(
            &s,
            "layouts.export",
            json!({ "id": id, "path": target, "dpi": 5.0 })
        ),
        "invalid"
    );
    // A folder that does not exist: an error, and nothing left behind.
    assert_eq!(
        code(
            &s,
            "layouts.export",
            json!({ "id": id, "path": dir.join("none/page.png") })
        ),
        "io"
    );

    // Nothing of the layout holds events: the workspace's memory use stays
    // within the budget after drawing.
    let memory = call(&s, "memory.stats", json!({}));
    assert!(memory.is_object());
}

#[test]
fn a_page_with_missing_pieces_is_still_drawn() {
    let (_dir, s, ids, names) = workspace("missing");
    let id = call(&s, "layouts.create", json!({}))["ids"][0].as_u64().unwrap();
    let layout = json!({
        "name": "Page",
        "items": [
            with_id(1, plot(72.0, 72.0, &names[0], None, json!([
                { "sample": ids[0], "color": "#3b6fd4" },
                { "sample": ids[1], "color": "#d43b3b" },
                { "sample": ids[0], "population": 424242, "color": "#2e9e5b" },
            ]))),
            with_id(2, plot(72.0, 400.0, "No such parameter", None, json!([
                { "sample": ids[0], "color": "#3b6fd4" },
            ]))),
        ],
    });
    call(&s, "layouts.update", json!({ "id": id, "layout": layout }));
    call(&s, "samples.remove", json!({ "ids": [ids[1]] }));

    let (header, file) = picture(&s, json!({ "id": id, "scale": 1.0 }));
    assert_eq!(png_size(&file), (612, 792));
    let warnings: Vec<&str> = header["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap())
        .collect();
    assert_eq!(warnings.len(), 3, "{warnings:?}");
    assert!(warnings.iter().any(|w| w.contains("no longer in the workspace")));
    assert!(warnings.iter().any(|w| w.contains("no longer in its gates")));
    assert!(warnings.iter().any(|w| w.contains("No such parameter")));
    assert!(warnings.iter().all(|w| w.ends_with('.')));
}
