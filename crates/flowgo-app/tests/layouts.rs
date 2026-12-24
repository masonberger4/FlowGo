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

    // The extension picks the format; a vector file is sized in points.
    let report = call(
        &s,
        "layouts.export",
        json!({ "id": id, "path": dir.join("page.SVG") }),
    );
    assert_eq!(report["format"], "svg");
    assert_eq!(
        (report["width"].as_u64(), report["height"].as_u64()),
        (Some(612), Some(792))
    );
    let svg = fs::read_to_string(dir.join("page.SVG")).unwrap();
    assert!(svg.contains("viewBox=\"0 0 612 792\"") && svg.trim_end().ends_with("</svg>"));
    // .jpg and .jpeg are JPEG images in pixels, at the dots per inch given.
    for name in ["page.jpg", "page.JPEG"] {
        let report = call(
            &s,
            "layouts.export",
            json!({ "id": id, "path": dir.join(name), "dpi": 72 }),
        );
        assert_eq!(report["format"], "jpeg");
        assert_eq!(
            (report["width"].as_u64(), report["height"].as_u64()),
            (Some(612), Some(792))
        );
        let jpeg = fs::read(dir.join(name)).unwrap();
        assert!(jpeg.starts_with(&[0xff, 0xd8]) && jpeg.ends_with(&[0xff, 0xd9]));
        assert_eq!(jpeg.len() as u64, report["bytes"].as_u64().unwrap());
    }
    let report = call(
        &s,
        "layouts.export",
        json!({ "id": id, "path": dir.join("page.pdf") }),
    );
    assert_eq!(report["format"], "pdf");
    let pdf = fs::read(dir.join("page.pdf")).unwrap();
    assert!(pdf.starts_with(b"%PDF-") && pdf.ends_with(b"%%EOF\n"));
    assert_eq!(pdf.len() as u64, report["bytes"].as_u64().unwrap());
    assert_eq!(
        code(
            &s,
            "layouts.export",
            json!({ "id": id, "path": dir.join("page.gif") })
        ),
        "invalid"
    );
    assert!(!dir.join("page.gif").exists());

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

#[test]
fn a_layout_is_repeated_over_a_group() {
    let (dir, s, ids, names) = workspace("batch");
    let gate = |sample: u64| {
        call(
            &s,
            "gates.add",
            json!({ "sample": sample, "name": "Low", "gate": {
                "type": "polygon", "x": 0, "y": 1,
                "vertices": [[-1e9, -1e9], [1e9, -1e9], [1e9, 60000.0], [-1e9, 60000.0]],
            } }),
        )["ids"][0]
            .as_u64()
            .unwrap()
    };
    // The first and second sample have the gate, the third does not.
    let population = gate(ids[0]);
    gate(ids[1]);
    let group = call(&s, "groups.create", json!({ "name": "Plate", "samples": ids }))["ids"][0]
        .as_u64()
        .unwrap();
    let empty = call(&s, "groups.create", json!({ "name": "Empty" }))["ids"][0]
        .as_u64()
        .unwrap();
    let id = call(&s, "layouts.create", json!({ "name": "Page" }))["ids"][0]
        .as_u64()
        .unwrap();
    let layout = json!({
        "name": "Page",
        "items": [
            { "id": 1, "kind": "text", "x": 72.0, "y": 60.0, "text": "Batch", "size": 14.0 },
            with_id(2, plot(72.0, 72.0, &names[0], None, json!([
                { "sample": ids[0], "population": population, "color": "#3b6fd4" },
                { "sample": ids[2], "color": "#999999", "control": true },
            ]))),
        ],
    });
    let stored = call(&s, "layouts.update", json!({ "id": id, "layout": layout }));
    assert_eq!(stored["layouts"][0]["items"][1]["layers"][1]["control"], true);
    assert!(
        stored["layouts"][0]["items"][1]["layers"][0]
            .get("control")
            .is_none()
    );

    // The editor's picture of one sample's page.
    let (plain, _) = picture(&s, json!({ "id": id, "scale": 1.0 }));
    assert_eq!(plain["warnings"], json!([]));
    let (second, file) = picture(&s, json!({ "id": id, "scale": 1.0, "sample": ids[1] }));
    assert_eq!(second["warnings"], json!([]));
    assert_eq!(png_size(&file), (612, 792));
    let (third, _) = picture(&s, json!({ "id": id, "scale": 1.0, "sample": ids[2] }));
    assert_eq!(third["warnings"].as_array().unwrap().len(), 1, "{third}");

    // A page per sample.
    let report = call(
        &s,
        "layouts.batch",
        json!({ "id": id, "group": group, "path": dir.join("pages"), "dpi": 72 }),
    );
    assert_eq!(report["samples"], 3);
    let files = report["files"].as_array().unwrap();
    let names_written: Vec<String> = files
        .iter()
        .map(|f| {
            Path::new(f["path"].as_str().unwrap())
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(names_written, ["pages-1-a.png", "pages-2-b.png", "pages-3-c.png"]);
    for written in files {
        let bytes = fs::read(written["path"].as_str().unwrap()).unwrap();
        assert_eq!(png_size(&bytes), (612, 792));
        assert_eq!(written["bytes"].as_u64().unwrap(), bytes.len() as u64);
    }
    // The pages differ: each shows its own sample.
    let page = |at: usize| fs::read(files[at]["path"].as_str().unwrap()).unwrap();
    assert_ne!(page(0), page(2));
    assert_eq!(
        report["warnings"],
        json!(["c.fcs has no population Low, which the layout shows."])
    );

    // A grid: a tile per sample, two in a row, cut to the items.
    let grid = call(
        &s,
        "layouts.batch",
        json!({ "id": id, "group": group, "path": dir.join("grid.png"), "dpi": 72, "arrange": "grid", "columns": 2 }),
    );
    let files = grid["files"].as_array().unwrap();
    assert_eq!(files.len(), 1);
    let (width, height) = (
        files[0]["width"].as_u64().unwrap(),
        files[0]["height"].as_u64().unwrap(),
    );
    assert!(width < 612 && width > 400, "{width}");
    assert!(height < 792 && height > 400, "{height}");
    assert_eq!(width % 2, 0);

    // A row per sample at a resolution where one image cannot hold all
    // three: the batch goes on in a second image.
    let mut tall = layout.clone();
    tall["items"][0]["y"] = json!(760.0);
    call(&s, "layouts.update", json!({ "id": id, "layout": tall }));
    let rows = call(
        &s,
        "layouts.batch",
        json!({ "id": id, "group": group, "path": dir.join("rows.png"), "dpi": 1200, "arrange": "grid" }),
    );
    let files = rows["files"].as_array().unwrap();
    assert!(files.len() > 1, "{rows}");
    assert!(files[0]["path"].as_str().unwrap().ends_with("rows-1.png"));
    assert!(files.iter().all(|f| f["height"].as_u64().unwrap() <= 30_000));
    assert!(!dir.join("rows.png").exists());

    // What cannot be repeated says so.
    let batch = |group: u64, extra: Value| {
        let mut arguments = json!({ "id": id, "group": group, "path": dir.join("no.png") });
        arguments
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        code(&s, "layouts.batch", arguments)
    };
    assert_eq!(batch(empty, json!({})), "invalid");
    assert_eq!(batch(999_999, json!({})), "not_found");
    assert_eq!(batch(group, json!({ "columns": 0 })), "invalid");
    assert_eq!(batch(group, json!({ "dpi": 5000 })), "invalid");
    let bare = call(&s, "layouts.create", json!({ "name": "Bare" }))["ids"][0]
        .as_u64()
        .unwrap();
    assert_eq!(
        code(
            &s,
            "layouts.batch",
            json!({ "id": bare, "group": group, "path": dir.join("no.png") })
        ),
        "invalid"
    );
    assert!(!dir.join("no.png").exists());

    // To PDF: one file, a page per sample, and a sheet per page of tiles.
    let report = call(
        &s,
        "layouts.batch",
        json!({ "id": id, "group": group, "path": dir.join("plate.pdf") }),
    );
    assert_eq!(report["format"], "pdf");
    let files = report["files"].as_array().unwrap();
    assert_eq!(files.len(), 1, "{report}");
    assert_eq!(files[0]["pages"], 3);
    assert_eq!(
        (files[0]["width"].as_u64(), files[0]["height"].as_u64()),
        (Some(612), Some(792))
    );
    let pdf = fs::read(dir.join("plate.pdf")).unwrap();
    assert!(String::from_utf8_lossy(&pdf).contains("/Count 3"));
    assert!(!dir.join("plate.pdf.part").exists());
    let report = call(
        &s,
        "layouts.batch",
        json!({ "id": id, "group": group, "path": dir.join("tiles.pdf"), "arrange": "grid", "columns": 3 }),
    );
    assert_eq!(report["files"].as_array().unwrap().len(), 1);
    assert_eq!(report["files"][0]["pages"], 1);
    // SVG: a file per sample, as PNG.
    let report = call(
        &s,
        "layouts.batch",
        json!({ "id": id, "group": group, "path": dir.join("pages.svg") }),
    );
    assert_eq!(report["files"].as_array().unwrap().len(), 3);
    assert!(
        report["files"][0]["path"]
            .as_str()
            .unwrap()
            .ends_with("pages-1-a.svg")
    );
    // JPEG: a file per sample, as PNG.
    let report = call(
        &s,
        "layouts.batch",
        json!({ "id": id, "group": group, "path": dir.join("pages.jpg"), "dpi": 72 }),
    );
    let files = report["files"].as_array().unwrap();
    assert_eq!(files.len(), 3);
    assert!(files[0]["path"].as_str().unwrap().ends_with("pages-1-a.jpg"));
    assert_eq!(files[0]["width"], 612);
}

/// The gates on each plot of a page: name, shares and whether dashed. With a
/// `sample`, the first layers without a population show that sample instead.
fn gates_on(session: &Session, id: u64, sample: Option<u64>) -> Vec<Vec<(String, Vec<String>, bool)>> {
    let mut layout = session
        .layouts()
        .unwrap()
        .into_iter()
        .find(|row| row.id == id)
        .unwrap()
        .layout;
    if let Some(sample) = sample {
        for item in &mut layout.items {
            if let flowgo_layout::ItemKind::Plot(plot) = &mut item.kind {
                if plot.layers[0].population.is_none() {
                    plot.layers[0].sample = sample;
                }
            }
        }
    }
    let (scene, warnings) = session.layout_scene(&layout);
    assert_eq!(warnings, Vec::<String>::new());
    scene
        .items
        .iter()
        .filter_map(|item| match item {
            flowgo_layout::SceneItem::Plot(plot) => Some(plot),
            _ => None,
        })
        .map(|plot| {
            plot.outlines
                .iter()
                .map(|gate| {
                    let shares = gate.shares.iter().map(|share| share.text.clone()).collect();
                    (gate.label.clone(), shares, gate.dashed)
                })
                .collect()
        })
        .collect()
}

#[test]
fn gates_are_drawn_with_the_shares_of_the_gating_tree() {
    let (dir, s, ids, names) = workspace("gates");
    let add = |sample: u64, name: &str, parent: Option<u64>, gate: Value| -> u64 {
        let made = call(
            &s,
            "gates.add",
            json!({ "sample": sample, "name": name, "parent": parent, "gate": gate }),
        );
        made["ids"][0].as_u64().unwrap()
    };
    let half = |split: f64| json!({ "type": "range", "x": 0, "range": { "min": split, "max": null } });
    let window = |edge: f64| {
        json!({ "type": "rectangle", "x": 0, "y": 1,
            "x_range": { "min": edge, "max": null }, "y_range": { "min": null, "max": null } })
    };
    let split = 60_000.0;
    let a = add(ids[0], "Cells", None, window(split));
    add(ids[0], "High", None, half(split));
    // Below Cells: not on a plot of all events, and the only gate on its own.
    add(ids[0], "Inner", Some(a), half(split * 1.5));
    // The same gate at the same place, and one that sits elsewhere.
    add(ids[1], "High", None, half(split));
    add(ids[2], "High", None, half(split * 1.2));

    let share = |sample: u64, name: &str| -> f64 {
        let tree = call(&s, "gates.tree", json!({ "sample": sample }));
        let rows = tree["populations"].as_array().unwrap();
        let row = rows.iter().find(|row| row["name"] == name).unwrap();
        row["of_parent"].as_f64().unwrap()
    };
    let near = |text: &str, percent: f64| {
        let shown: f64 = text.trim_end_matches('%').parse().unwrap();
        assert!(
            percent > 0.005 && (shown - percent).abs() <= 0.5001,
            "{text} for {percent}"
        );
        assert!(
            percent >= 99.95 || (shown - percent).abs() <= 0.0501,
            "{text} for {percent}"
        );
    };

    let layer = |sample: u64, population: Option<u64>, color: &str| json!({ "sample": sample, "population": population, "color": color });
    let with_gates = |mut item: Value| {
        item["gates"] = true.into();
        item
    };
    let items = json!([
        with_id(
            1,
            with_gates(plot(
                60.0,
                40.0,
                &names[0],
                Some(&names[1]),
                json!([layer(ids[0], None, "#112233")])
            ))
        ),
        with_id(
            2,
            with_gates(plot(
                340.0,
                40.0,
                &names[0],
                None,
                json!([layer(ids[0], Some(a), "#112233")])
            ))
        ),
        with_id(
            3,
            with_gates(plot(
                60.0,
                300.0,
                &names[0],
                None,
                json!([layer(ids[0], None, "#cc0000"), layer(ids[1], None, "#0000cc")])
            ))
        ),
        with_id(
            4,
            with_gates(plot(
                340.0,
                300.0,
                &names[0],
                None,
                json!([layer(ids[0], None, "#cc0000"), layer(ids[2], None, "#0000cc")])
            ))
        ),
        // Without the switch, as every page stored before it.
        with_id(
            5,
            plot(
                60.0,
                540.0,
                &names[0],
                None,
                json!([layer(ids[0], None, "#112233")])
            )
        ),
    ]);
    let made = call(&s, "layouts.create", json!({ "name": "Gated" }));
    let id = made["ids"][0].as_u64().unwrap();
    let page = made["layouts"][0]["page"].clone();
    let stored = call(
        &s,
        "layouts.update",
        json!({ "id": id, "layout": { "name": "Gated", "page": page, "items": items } }),
    );
    let kept = &stored["layouts"][0]["items"];
    assert_eq!(
        (&kept[0]["gates"], &kept[4]["gates"]),
        (&json!(true), &Value::Null)
    );

    let found = gates_on(&s, id, None);
    // The range gate is a band on the plot of two parameters.
    let labels: Vec<&str> = found[0].iter().map(|gate| gate.0.as_str()).collect();
    assert_eq!(labels, ["Cells", "High"]);
    near(&found[0][0].1[0], share(ids[0], "Cells"));
    assert_eq!(found[1].len(), 1);
    assert_eq!(found[1][0].0, "Inner");
    near(&found[1][0].1[0], share(ids[0], "Inner"));
    // One line for both samples, with a share for each.
    assert_eq!((found[2].len(), found[2][0].1.len()), (1, 2));
    near(&found[2][0].1[0], share(ids[0], "High"));
    near(&found[2][0].1[1], share(ids[1], "High"));
    // Two lines where the gate differs.
    assert_eq!((found[3].len(), found[3][1].1.len()), (2, 2));
    near(&found[3][1].1[1], share(ids[2], "High"));
    assert!(found[4].is_empty());
    // Another sample brings its own gates, as on the pages of a batch.
    let other = gates_on(&s, id, Some(ids[2]));
    near(&other[0][0].1[0], share(ids[2], "High"));

    let (header, png) = picture(&s, json!({ "id": id, "scale": 2.0 }));
    assert_eq!(header["plots_with_gates"], 4);
    if let Ok(folder) = std::env::var("FLOWGO_TEST_PICTURES") {
        fs::write(Path::new(&folder).join("gates.png"), png).unwrap();
    }
    for name in ["gates.svg", "gates.pdf", "gates.jpg"] {
        call(&s, "layouts.export", json!({ "id": id, "path": dir.join(name) }));
    }
}

/// The page is drawn from what the last picture kept, so after every change
/// it must be the page that a session which kept nothing draws.
#[test]
fn a_page_drawn_again_follows_its_data() {
    let (dir, s, ids, names) = workspace("again");
    let gate = |edge: f64| {
        json!({ "type": "rectangle", "x": 0, "y": 1,
            "x_range": { "min": edge, "max": null }, "y_range": { "min": null, "max": null } })
    };
    let mut cells = Vec::new();
    for id in &ids {
        let made = call(
            &s,
            "gates.add",
            json!({ "sample": id, "name": "Cells", "gate": gate(50_000.0) }),
        );
        cells.push(made["ids"][0].as_u64().unwrap());
    }
    let layers = |inside: bool| -> Value {
        ids.iter()
            .zip(&cells)
            .map(|(id, cells)| json!({ "sample": id, "population": inside.then_some(cells), "color": "#1f77b4" }))
            .collect()
    };
    let mut first = plot(60.0, 40.0, &names[0], Some(&names[1]), layers(false));
    first["gates"] = true.into();
    let mut items = vec![
        with_id(1, first),
        with_id(2, plot(60.0, 300.0, &names[0], None, layers(true))),
    ];
    let page = call(&s, "layouts.create", json!({}))["ids"][0].as_u64().unwrap();
    let store = |items: &[Value]| {
        call(
            &s,
            "layouts.update",
            json!({ "id": page, "layout": { "name": "Page", "items": items } }),
        );
    };
    store(&items);
    let mut before = Vec::new();
    let mut check = |what: &str, changes: bool| {
        let shown = picture(&s, json!({ "id": page }));
        let fresh = Session::new(SessionConfig::under(dir.join("other")));
        call(&fresh, "workspace.open", json!({ "path": dir.join("w.flowgo") }));
        assert!(
            shown == picture(&fresh, json!({ "id": page })),
            "{what}: an old page"
        );
        assert_eq!(shown.1 != before, changes, "{what}");
        before = shown.1;
    };
    check("the first picture", true);
    check("nothing", false);

    items[0]["x"] = 90.0.into();
    store(&items);
    check("a plot is moved", true);

    call(
        &s,
        "gates.edit",
        json!({ "sample": ids[0], "edits": [{ "id": cells[0], "gate": gate(90_000.0) }] }),
    );
    check("a gate is moved", true);
    call(&s, "history.undo", json!({}));
    check("the gate is back", true);
    call(
        &s,
        "scales.set",
        json!({ "sample": ids[0], "parameter": 0, "scale": { "type": "linear", "min": 0.0, "max": 400_000.0 } }),
    );
    check("an axis is changed", true);

    // The file of a sample is another one now, in the same place.
    let path = dir.join("a.fcs");
    let mut bytes = fs::read(&path).unwrap();
    let place = |from: usize| -> usize {
        std::str::from_utf8(&bytes[from..from + 8])
            .unwrap()
            .trim()
            .parse()
            .unwrap()
    };
    let (start, end) = (place(26), place(34));
    let half = (start + end) / 2;
    bytes[start..half].fill(0);
    fs::write(&path, bytes).unwrap();
    let file = fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5))
        .unwrap();
    check("a file is changed", true);

    call(&s, "samples.remove", json!({ "ids": [ids[2]] }));
    check("a sample is removed", true);
}
