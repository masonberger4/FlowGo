//! The default scatter axes of a cytometer whose scatter range is far
//! beyond any event: fitted to the events, and the same across a plate.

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

/// Writes a made-up A8 file: FSC-A spread evenly up to `top`, FSC-H and a
/// fluorescence area.
fn write_a8(path: &Path, plate: &str, well: &str, top: f32) {
    const EVENTS: usize = 2_000;
    let mut data = Vec::new();
    for event in 0..EVENTS {
        let share = (event + 1) as f32 / EVENTS as f32;
        for value in [top * share, 60_000.0 * share, 5_000.0 * share] {
            data.extend_from_slice(&value.to_le_bytes());
        }
    }
    let mut text = format!(
        "|$BEGINANALYSIS|0|$ENDANALYSIS|0|$BEGINSTEXT|0|$ENDSTEXT|0|$BEGINDATA|4096|$ENDDATA|{}|\
         $BYTEORD|1,2,3,4|$DATATYPE|F|$MODE|L|$NEXTDATA|0|$PAR|3|$TOT|{EVENTS}|$CYT|FACSDiscover A8|\
         $PLATEID|{plate}|$WELLID|{well}|",
        4096 + data.len() - 1
    );
    for (at, name, range) in [
        (1, "FSC-A", "2147483648"),
        (2, "FSC-H", "65536"),
        (3, "B5 (575)-A", "2147483648"),
    ] {
        text.push_str(&format!("$P{at}N|{name}|$P{at}B|32|$P{at}E|0,0|$P{at}R|{range}|"));
    }
    let mut file = vec![b' '; 4096];
    let head = format!(
        "FCS3.1    {:>8}{:>8}{:>8}{:>8}{:>8}{:>8}",
        256,
        256 + text.len() - 1,
        4096,
        4096 + data.len() - 1,
        0,
        0
    );
    file[..head.len()].copy_from_slice(head.as_bytes());
    file[256..256 + text.len()].copy_from_slice(text.as_bytes());
    file.extend(data);
    fs::write(path, file).unwrap();
}

fn workspace(name: &str) -> (Session, PathBuf) {
    let dir = std::env::temp_dir().join(format!("flowgo-scatter-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let session = Session::new(SessionConfig::under(dir.join("app")));
    call(
        &session,
        "workspace.create",
        json!({ "path": dir.join("w.flowgo") }),
    );
    (session, dir)
}

fn add(session: &Session, path: &Path) -> u64 {
    call(session, "samples.add", json!({ "paths": [path] }))["added"][0]
        .as_u64()
        .unwrap()
}

fn row(session: &Session, sample: u64, at: usize) -> Value {
    call(session, "scales.list", json!({ "sample": sample }))[at].clone()
}

#[test]
fn a_plate_shares_axes_fitted_to_its_events() {
    let (session, dir) = workspace("plate");
    let mut samples = Vec::new();
    for (at, top) in [2.0e7, 4.0e7, 3.0e7, 2.5e7].into_iter().enumerate() {
        let path = dir.join(format!("A0{}.fcs", at + 1));
        write_a8(&path, "P1", &format!("A0{}", at + 1), top);
        samples.push(add(&session, &path));
    }
    let first = row(&session, samples[0], 0);
    let max = first["scale"]["max"].as_f64().unwrap();
    assert!((3.8e7..5.0e7).contains(&max), "the brightest sample fits: {max}");
    assert_eq!(first["scale"]["min"], json!(0.0));
    assert_eq!(
        first["stored"],
        json!(false),
        "looking at a sample changes nothing"
    );
    for sample in &samples {
        assert_eq!(row(&session, *sample, 0)["scale"], first["scale"]);
    }
    // Only the scatter area is out of proportion: the others stay as they were.
    assert_eq!(
        row(&session, samples[0], 1)["scale"],
        json!({ "type": "linear", "min": 0.0, "max": 65536.0 })
    );
    assert_eq!(row(&session, samples[0], 2)["scale"]["type"], json!("biex"));

    // A sample added later does not move the axes; another plate has its own.
    let late = dir.join("H12.fcs");
    write_a8(&late, "P1", "H12", 2.0e8);
    let late = add(&session, &late);
    assert_eq!(row(&session, late, 0)["scale"], first["scale"]);
    let other = dir.join("other.fcs");
    write_a8(&other, "P2", "A01", 2.0e8);
    let other = add(&session, &other);
    assert!(row(&session, other, 0)["scale"]["max"].as_f64().unwrap() > 1.9e8);

    // A file for FlowJo says the axis the plot shows, not the declared range.
    let wsp = dir.join("plate.wsp");
    call(&session, "flowjo.save", json!({ "path": wsp }));
    let back = Session::new(SessionConfig::under(dir.join("back")));
    let report = call(
        &back,
        "flowjo.import",
        json!({ "path": wsp, "target": dir.join("back.flowgo") }),
    );
    let read = report["added"][0].as_u64().unwrap();
    assert_eq!(row(&back, read, 0)["scale"], first["scale"]);

    // The first gate stores the axis it was drawn on.
    call(
        &session,
        "gates.add",
        json!({ "sample": samples[0], "name": "Cells", "parent": null, "gate": {
            "type": "rectangle", "x": 0, "y": 1,
            "x_range": { "min": 1.0e6, "max": 1.0e7 }, "y_range": { "min": 0.0, "max": 6.0e4 } } }),
    );
    let gated = row(&session, samples[0], 0);
    assert_eq!(
        (&gated["scale"], &gated["stored"]),
        (&first["scale"], &json!(true))
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn files_that_are_gone_leave_the_declared_range() {
    let (session, dir) = workspace("gone");
    let path = dir.join("A01.fcs");
    write_a8(&path, "P1", "A01", 2.0e7);
    let sample = add(&session, &path);
    fs::remove_file(&path).unwrap();
    assert_eq!(row(&session, sample, 0)["scale"]["max"], json!(2_147_483_648.0));
    let _ = fs::remove_dir_all(&dir);
}
