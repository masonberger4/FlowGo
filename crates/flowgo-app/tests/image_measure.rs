//! Measurements of cells from made-up images, against what was drawn.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use serde_json::{Value, json};

const EVENTS: usize = 400;
const WIDTH: usize = 48;
const HEIGHT: usize = 40;
const SIDE: &str = "SSC (Imaging)";
const GREEN: &str = "Imaging_BP/534/46/LP/505";
const ORANGE: &str = "Imaging_BP/598/60/LP/570";
const CHANNELS: [&str; 3] = [SIDE, GREEN, ORANGE];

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

/// A little-endian FCS 3.1 file of 32-bit floats.
fn write_fcs(path: &Path, names: &[&str], columns: &[Vec<f32>]) {
    let events = columns[0].len();
    let data_len = events * columns.len() * 4;
    let text = |start: usize| {
        let mut text = format!(
            "|$BEGINANALYSIS|0|$ENDANALYSIS|0|$BEGINSTEXT|0|$ENDSTEXT|0|$BEGINDATA|{start:08}|$ENDDATA|{:08}|\
             $BYTEORD|1,2,3,4|$DATATYPE|F|$MODE|L|$NEXTDATA|0|$PAR|{}|$TOT|{events}|$CYT|Test cytometer|",
            start + data_len - 1,
            names.len(),
        );
        for (at, name) in names.iter().enumerate() {
            let n = at + 1;
            text.push_str(&format!("$P{n}B|32|$P{n}E|0,0|$P{n}N|{name}|$P{n}R|262144|"));
        }
        text
    };
    let start = 58 + text(0).len();
    let text = text(start);
    let mut bytes = format!(
        "FCS3.1    {:>8}{:>8}{:>8}{:>8}{:>8}{:>8}",
        58,
        start - 1,
        start,
        start + data_len - 1,
        0,
        0
    )
    .into_bytes();
    bytes.extend_from_slice(text.as_bytes());
    for event in 0..events {
        for column in columns {
            bytes.extend_from_slice(&column[event].to_le_bytes());
        }
    }
    fs::write(path, bytes).unwrap();
}

/// A repeatable number from 0 to 1 for event `at`.
fn random(at: usize, salt: u64) -> f64 {
    let mut z = (at as u64 + 1)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(salt.wrapping_mul(0xD1B5_4A32_D192_ED03));
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
}

/// The cell of a row: how bright it is, and whether it is long.
struct Cell {
    bright: f64,
    long: bool,
}

fn cell(row: usize) -> Cell {
    Cell {
        bright: 0.2 + random(row, 1),
        long: row % 5 == 0,
    }
}

/// The image of a row: an ellipse on a noisy background. Orange light sits
/// where green light does, three columns to the right.
fn tiff(row: usize) -> Vec<u8> {
    let Cell { bright, long } = cell(row);
    let (rx, ry) = if long { (16.0, 6.0) } else { (9.0, 9.0) };
    let mut out = b"II*\0".to_vec();
    out.extend_from_slice(&0_u32.to_le_bytes());
    let mut link = 4_usize;
    for (at, name) in CHANNELS.iter().enumerate() {
        let strip = out.len() as u32;
        for pixel in 0..WIDTH * HEIGHT {
            let (x, y) = ((pixel % WIDTH) as f64 - 24.0, (pixel / WIDTH) as f64 - 20.0);
            let inside = (x / rx).powi(2) + (y / ry).powi(2) <= 1.0;
            let shift = if at == 2 { 3.0 } else { 0.0 };
            let light = match at {
                0 => bright,
                _ => bright * (1.0 - ((x - shift) / 40.0).powi(2) - (y / 40.0).powi(2)),
            };
            let noise = 0.01 * (random(row * WIDTH * HEIGHT + pixel, at as u64 + 7) - 0.5);
            let value = 0.1 + noise + if inside { light } else { 0.0 };
            out.extend_from_slice(&(value as f32).to_le_bytes());
        }
        let text_at = out.len() as u32;
        out.extend_from_slice(name.as_bytes());
        out.push(0);
        if out.len() % 2 == 1 {
            out.push(0);
        }
        let ifd = out.len() as u32;
        out[link..link + 4].copy_from_slice(&ifd.to_le_bytes());
        let tags: [(u16, u16, u32, u32); 11] = [
            (256, 4, 1, WIDTH as u32),
            (257, 4, 1, HEIGHT as u32),
            (258, 3, 1, 32),
            (259, 3, 1, 1),
            (262, 3, 1, 1),
            (273, 4, 1, strip),
            (277, 3, 1, 1),
            (278, 4, 1, HEIGHT as u32),
            (279, 4, 1, (WIDTH * HEIGHT * 4) as u32),
            (285, 2, name.len() as u32 + 1, text_at),
            (339, 3, 1, 3),
        ];
        out.extend_from_slice(&(tags.len() as u16).to_le_bytes());
        for (tag, kind, count, value) in tags {
            out.extend_from_slice(&tag.to_le_bytes());
            out.extend_from_slice(&kind.to_le_bytes());
            out.extend_from_slice(&count.to_le_bytes());
            out.extend_from_slice(&value.to_le_bytes());
        }
        link = out.len();
        out.extend_from_slice(&0_u32.to_le_bytes());
    }
    out
}

/// Whether a row has an image: two of three do, and neither the first nor
/// the last, so that the folder does not give the numbering away.
fn has_image(row: usize) -> bool {
    row % 3 != 0 && row != EVENTS - 1
}

struct Fixture {
    session: Session,
    dir: PathBuf,
    images: PathBuf,
    sample: u64,
}

/// A sample whose third parameter is `third`, with the brightness of the
/// cells in it, and its images numbered from `first`.
fn fixture(name: &str, third: &str, first: usize) -> Fixture {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "flowgo-measure-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    let images = dir.join("images");
    fs::create_dir_all(&images).unwrap();
    let column = |f: &dyn Fn(usize) -> f64| (0..EVENTS).map(|row| f(row) as f32).collect::<Vec<f32>>();
    write_fcs(
        &dir.join("Sample_001.fcs"),
        &["FSC-A", "Half", third],
        &[
            column(&|row| 1000.0 + 1000.0 * random(row, 3)),
            column(&|row| if row < 100 { 1000.0 } else { 200_000.0 }),
            column(&|row| 50_000.0 * cell(row).bright * (1.0 + 0.05 * random(row, 4))),
        ],
    );
    for row in (0..EVENTS).filter(|row| has_image(*row)) {
        fs::write(
            images.join(format!("Sample_001_{:08}.tiff", row + first)),
            tiff(row),
        )
        .unwrap();
    }
    let session = Session::new(SessionConfig::under(dir.join("app")));
    call(
        &session,
        "workspace.create",
        json!({ "path": dir.join("w.flowgo") }),
    );
    let report = call(
        &session,
        "samples.add",
        json!({ "paths": [dir.join("Sample_001.fcs")] }),
    );
    let sample = report["added"][0].as_u64().unwrap();
    Fixture {
        session,
        dir,
        images,
        sample,
    }
}

fn parameters(session: &Session, sample: u64) -> Vec<String> {
    call(session, "scales.list", json!({ "sample": sample }))
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["name"].as_str().unwrap().to_owned())
        .collect()
}

fn position(session: &Session, sample: u64, name: &str) -> usize {
    parameters(session, sample)
        .iter()
        .position(|n| n == name)
        .unwrap_or_else(|| panic!("no parameter {name}"))
}

/// Draws a gate over a range of a parameter, and returns its id.
fn gate(
    session: &Session,
    sample: u64,
    name: &str,
    parameter: &str,
    range: Value,
    parent: Option<u64>,
) -> u64 {
    let x = position(session, sample, parameter);
    let added = call(
        session,
        "gates.add",
        json!({ "sample": sample, "name": name, "parent": parent, "gate": { "type": "range", "x": x, "range": range } }),
    );
    added["ids"][0].as_u64().unwrap()
}

fn count(session: &Session, sample: u64, name: &str) -> u64 {
    call(session, "gates.tree", json!({ "sample": sample }))["populations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == name)
        .and_then(|row| row["count"].as_u64())
        .unwrap()
}

fn rows(wanted: impl Fn(usize) -> bool) -> u64 {
    (0..EVENTS).filter(|row| has_image(*row) && wanted(*row)).count() as u64
}

#[test]
fn every_cell_gets_the_measurements_of_its_own_image() {
    for first in [0, 1] {
        let f = fixture("own", "SSC (Imaging)-A", first);
        let check = call(
            &f.session,
            "images.check",
            json!({ "sample": f.sample, "folder": f.images }),
        );
        assert_eq!(check["numbering"], "matched", "{check}");
        assert_eq!(check["first"], first);
        assert_eq!(check["outline"], SIDE);
        assert_eq!(check["parameter"], "SSC (Imaging)-A");
        assert_eq!(check["warning"], Value::Null);
        assert!(check["agreement"][first].as_f64().unwrap() > 0.9);
        assert!(check["agreement"][1 - first].as_f64().unwrap() < 0.4);

        let run = call(
            &f.session,
            "images.measure",
            json!({ "sample": f.sample, "folder": f.images }),
        );
        let measured = rows(|_| true);
        assert_eq!(run["record"]["used"], measured);
        assert_eq!(run["record"]["summary"], format!("{measured} cells measured"));
        assert_eq!(run["record"]["spec"]["first"], first);
        // Size, 9 of each of 3 channels, and 2 of the one pair.
        assert_eq!(run["record"]["outputs"].as_array().unwrap().len(), 1 + 27 + 2);

        // Long cells by their images are the rows drawn long, and those as
        // bright in the image as in the file are the same rows.
        let shape = "Image Eccentricity (SSC)";
        let long = gate(&f.session, f.sample, "Long", shape, json!({ "min": 0.3 }), None);
        assert_eq!(count(&f.session, f.sample, "Long"), rows(|row| cell(row).long));
        gate(&f.session, f.sample, "Round", shape, json!({ "max": 0.1 }), None);
        assert_eq!(count(&f.session, f.sample, "Round"), rows(|row| !cell(row).long));
        let max = "Image Max Intensity (SSC)";
        gate(
            &f.session,
            f.sample,
            "Bright",
            max,
            json!({ "min": 0.7 }),
            Some(long),
        );
        let bright = rows(|row| cell(row).long && cell(row).bright > 0.7);
        let counted = count(&f.session, f.sample, "Bright");
        assert!(counted.abs_diff(bright) <= 1, "{counted} for {bright}");
        // An event without an image has no value, so it is in no gate.
        gate(
            &f.session,
            f.sample,
            "Any",
            "Image Size",
            json!({ "min": 0.0 }),
            None,
        );
        assert_eq!(count(&f.session, f.sample, "Any"), measured);

        // Orange light leans to the right of green light.
        let apart = "Image Delta Center of Mass (534/46 to 598/60)";
        gate(
            &f.session,
            f.sample,
            "Apart",
            apart,
            json!({ "min": 0.05, "max": 1.0 }),
            None,
        );
        assert_eq!(count(&f.session, f.sample, "Apart"), measured);
        let _ = fs::remove_dir_all(&f.dir);
    }
}

#[test]
fn a_run_covers_a_population_is_undone_and_is_measured_again() {
    let f = fixture("again", "SSC (Imaging)-A", 1);
    let before = parameters(&f.session, f.sample);
    let early = gate(
        &f.session,
        f.sample,
        "Early",
        "Half",
        json!({ "max": 100_000.0 }),
        None,
    );
    let run = call(
        &f.session,
        "images.measure",
        json!({
            "sample": f.sample, "folder": f.images, "population": early,
            "channels": [GREEN, SIDE], "measures": ["size", "total", "correlation"],
        }),
    );
    let measured = rows(|row| row < 100);
    assert_eq!(run["record"]["used"], measured);
    let made = &parameters(&f.session, f.sample)[before.len()..];
    assert_eq!(
        made,
        [
            "Image Size",
            "Image Total Intensity (SSC)",
            "Image Total Intensity (534/46)"
        ]
    );
    gate(
        &f.session,
        f.sample,
        "Sized",
        "Image Size",
        json!({ "min": 100.0 }),
        None,
    );
    assert_eq!(count(&f.session, f.sample, "Sized"), measured);

    // A second run gets names of its own.
    let second = call(
        &f.session,
        "images.measure",
        json!({ "sample": f.sample, "folder": f.images, "measures": ["size"], "threshold": 0.05 }),
    );
    assert_eq!(second["record"]["outputs"][0]["name"], "Image Size_2");
    assert_eq!(second["record"]["spec"]["threshold"], 0.05);
    call(&f.session, "history.undo", json!({}));
    assert_eq!(parameters(&f.session, f.sample).len(), before.len() + 3);
    call(&f.session, "workspace.close", json!({}));

    // Elsewhere, without the stored values, they come from the images.
    let elsewhere = Session::new(SessionConfig::under(f.dir.join("elsewhere")));
    let path = f.dir.join("w.flowgo");
    call(&elsewhere, "workspace.open", json!({ "path": path }));
    assert_eq!(count(&elsewhere, f.sample, "Sized"), measured);
    call(&elsewhere, "workspace.close", json!({}));

    // Without the images the sample says what is missing, and works again
    // once the measurements are removed.
    fs::rename(&f.images, f.dir.join("moved")).unwrap();
    let bare = Session::new(SessionConfig::under(f.dir.join("bare")));
    call(&bare, "workspace.open", json!({ "path": path }));
    let ask =
        json!({ "sample": f.sample, "requests": [{ "population": null, "stat": "median", "parameter": 0 }] });
    match dispatch(&bare, "stats.compute", ask.clone()) {
        Err(error) => assert!(error.message.contains("Put them back"), "{}", error.message),
        other => panic!("{other:?}"),
    }
    let id = call(&bare, "embed.list", json!({ "sample": f.sample }))[0]["id"].clone();
    call(&bare, "embed.remove", json!({ "id": id }));
    call(&bare, "stats.compute", ask);
    let _ = fs::remove_dir_all(&f.dir);
}

#[test]
fn images_that_cannot_be_placed_are_not_measured() {
    let f = fixture("unplaced", "Other-A", 1);
    let ask = |more: Value| {
        let mut ask = json!({ "sample": f.sample, "folder": f.images, "measures": ["size"] });
        ask.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        ask
    };
    // Nothing in the file shows what the images show.
    assert_eq!(refused(&f.session, "images.measure", ask(json!({}))), "numbering");
    let run = call(&f.session, "images.measure", ask(json!({ "first": 1 })));
    assert_eq!(run["record"]["used"], rows(|_| true));
    assert_eq!(
        refused(&f.session, "images.measure", ask(json!({ "threshold": 0.0 }))),
        "invalid"
    );
    assert_eq!(
        refused(
            &f.session,
            "images.measure",
            ask(json!({ "first": 1, "measures": [] }))
        ),
        "invalid"
    );
    assert_eq!(
        refused(&f.session, "images.measure", ask(json!({ "outline": "None" }))),
        "not_found"
    );
    let _ = fs::remove_dir_all(&f.dir);
}

#[test]
fn a_wrong_numbering_or_sample_is_pointed_out() {
    let f = fixture("wrong", "SSC (Imaging)-A", 1);
    let wrong = call(
        &f.session,
        "images.check",
        json!({ "sample": f.sample, "folder": f.images, "first": 0 }),
    );
    assert_eq!(wrong["first"], 0);
    assert!(wrong["warning"].as_str().unwrap().contains("start at 1"));

    // The images of other cells under this sample's name.
    for row in (0..EVENTS).filter(|row| has_image(*row)) {
        let path = f.images.join(format!("Sample_001_{:08}.tiff", row + 1));
        fs::write(path, tiff(row + 7919)).unwrap();
    }
    let strange = call(
        &f.session,
        "images.check",
        json!({ "sample": f.sample, "folder": f.images }),
    );
    assert_eq!(strange["numbering"], "assumed");
    assert!(strange["warning"].as_str().unwrap().contains("another sample"));
    let _ = fs::remove_dir_all(&f.dir);
}

#[test]
fn the_outline_of_a_cell_can_be_shown() {
    let f = fixture("outline", "SSC (Imaging)-A", 1);
    let ask = |file: &str| json!({ "folder": f.images, "file": file, "outline": SIDE, "threshold": 0.1 });
    let frame = match dispatch(&f.session, "images.outline", ask("Sample_001_00000002.tiff")) {
        Ok(Reply::Frame(frame)) => frame,
        other => panic!("{other:?}"),
    };
    assert_eq!(frame.header["width"], WIDTH);
    assert_eq!(frame.data.len(), WIDTH * HEIGHT);
    let inside = |x: usize, y: usize| frame.data[y * WIDTH + x] == 1;
    assert!(inside(24, 20) && !inside(2, 2));
    let size = frame.data.iter().map(|b| u64::from(*b)).sum::<u64>();
    assert_eq!(frame.header["size"], size);
    assert_eq!(
        refused(&f.session, "images.outline", ask("../w.flowgo")),
        "invalid"
    );
    assert_eq!(
        refused(&f.session, "images.outline", ask("Sample_001_00000001.tiff")),
        "not_found"
    );
    let _ = fs::remove_dir_all(&f.dir);
}
