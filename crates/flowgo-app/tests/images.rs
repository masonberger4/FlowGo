//! Cell images of a population, from a folder of per-event TIFFs.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use flowgo_fcs::FcsFile;
use serde_json::{Value, json};

const SAMPLE: &str = "fortessa_fcs3.0_float_be.fcs";
const CHANNELS: [&str; 3] = ["LightLoss (Imaging)", "FSC", "SSC (Imaging)"];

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

/// A little-endian TIFF with one 32-bit float page per channel, 4 by 3
/// pixels, each pixel `seed + channel + pixel / 100`.
fn tiff(seed: f32) -> Vec<u8> {
    let (width, height) = (4_u32, 3_u32);
    let mut out = b"II*\0".to_vec();
    out.extend_from_slice(&0_u32.to_le_bytes());
    let mut link = 4_usize;
    for (at, name) in CHANNELS.iter().enumerate() {
        let strip = out.len() as u32;
        for pixel in 0..width * height {
            out.extend_from_slice(&(seed + at as f32 + pixel as f32 / 100.0).to_le_bytes());
        }
        let mut text = name.as_bytes().to_vec();
        text.push(0);
        let text_at = out.len() as u32;
        out.extend_from_slice(&text);
        if out.len() % 2 == 1 {
            out.push(0);
        }
        // Four bytes or fewer are held in the entry itself.
        let text_value = if text.len() <= 4 {
            let mut inline = [0_u8; 4];
            inline[..text.len()].copy_from_slice(&text);
            u32::from_le_bytes(inline)
        } else {
            text_at
        };
        let ifd = out.len() as u32;
        out[link..link + 4].copy_from_slice(&ifd.to_le_bytes());
        let tags: [(u16, u16, u32, u32); 11] = [
            (256, 4, 1, width),
            (257, 4, 1, height),
            (258, 3, 1, 32),
            (259, 3, 1, 1),
            (262, 3, 1, 1),
            (273, 4, 1, strip),
            (277, 3, 1, 1),
            (278, 4, 1, height),
            (279, 4, 1, width * height * 4),
            (285, 2, text.len() as u32, text_value),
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

struct Fixture {
    session: Session,
    dir: PathBuf,
    sample: u64,
    gate: u64,
    events: u64,
    /// The rows in the gate, ascending.
    inside: Vec<u64>,
}

fn workspace(name: &str) -> Fixture {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "flowgo-images-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let session = Session::new(SessionConfig::under(dir.join("app")));
    call(
        &session,
        "workspace.create",
        json!({ "path": dir.join("w.flowgo") }),
    );
    let report = call(&session, "samples.add", json!({ "paths": [fixture(SAMPLE)] }));
    let sample = report["added"][0].as_u64().unwrap();
    let x = call(&session, "scales.list", json!({ "sample": sample }))
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["scale"]["type"] == "linear" && row["name"] != "Time")
        .map(|row| row["index"].as_u64().unwrap() as usize)
        .unwrap();
    let original = FcsFile::open(fixture(SAMPLE)).unwrap();
    let column = original.read_column(x).unwrap();
    let mut sorted = column.clone();
    sorted.sort_by(f32::total_cmp);
    let split = f64::from(sorted[sorted.len() * 19 / 20]).max(4096.0);
    let added = call(
        &session,
        "gates.add",
        json!({ "sample": sample, "name": "Bright", "gate": { "type": "range", "x": x, "range": { "min": split } } }),
    );
    let gate = added["ids"][0].as_u64().unwrap();
    let count = call(&session, "gates.tree", json!({ "sample": sample }))["populations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "Bright")
        .map(|row| row["count"].as_u64().unwrap())
        .unwrap();
    // The rows in the gate, as FlowGo counts them: the brightest `count`.
    let mut order: Vec<u64> = (0..column.len() as u64).collect();
    order.sort_by(|&a, &b| column[b as usize].total_cmp(&column[a as usize]));
    let mut inside: Vec<u64> = order[..count as usize].to_vec();
    inside.sort_unstable();
    Fixture {
        session,
        dir,
        sample,
        gate,
        events: original.event_count(),
        inside,
    }
}

/// Writes an image for every even row, numbered from `first`, into a folder
/// named for the sample, with images of another sample beside them.
fn images(fixture: &Fixture, first: u64) -> PathBuf {
    let folder = fixture.dir.join("images");
    fs::create_dir_all(&folder).unwrap();
    let sample = SAMPLE.trim_end_matches(".fcs");
    for row in (0..fixture.events).step_by(2) {
        fs::write(
            folder.join(format!("{sample}_{:08}.tiff", row + first)),
            tiff(row as f32),
        )
        .unwrap();
    }
    fs::write(folder.join("Other_00000001.tiff"), tiff(0.0)).unwrap();
    fs::write(folder.join("notes.txt"), "not an image").unwrap();
    folder
}

#[test]
fn lists_the_images_of_a_population() {
    let f = workspace("list");
    let folder = images(&f, 1);
    let even: Vec<u64> = f.inside.iter().copied().filter(|row| row % 2 == 0).collect();
    assert!(even.len() > 2, "the gate needs a few even rows");
    let list = call(
        &f.session,
        "images.list",
        json!({ "sample": f.sample, "population": f.gate, "folder": folder, "limit": 2 }),
    );
    assert_eq!(list["image_sample"], SAMPLE.trim_end_matches(".fcs"));
    assert_eq!(list["images"], f.events.div_ceil(2));
    assert_eq!(list["population_events"], f.inside.len() as u64);
    assert_eq!(list["with_images"], even.len() as u64);
    assert_eq!(list["channels"], json!(CHANNELS));
    let rows: Vec<u64> = list["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["row"].as_u64().unwrap())
        .collect();
    assert_eq!(rows, even[..2]);
    assert_eq!(
        list["events"][0]["file"],
        format!("{}_{:08}.tiff", SAMPLE.trim_end_matches(".fcs"), even[0] + 1)
    );

    // The next page.
    let next = call(
        &f.session,
        "images.list",
        json!({ "sample": f.sample, "population": f.gate, "folder": folder, "offset": 2, "limit": 1 }),
    );
    assert_eq!(next["events"][0]["row"], even[2]);

    // All events.
    let all = call(
        &f.session,
        "images.list",
        json!({ "sample": f.sample, "folder": folder }),
    );
    assert_eq!(all["population_events"], f.events);
    assert_eq!(all["with_images"], f.events.div_ceil(2));
    assert_eq!(all["past_end"], 0);
    assert_eq!(all["events"].as_array().unwrap().len(), 48);
}

#[test]
fn reads_the_numbering_from_the_folder() {
    let f = workspace("numbering");
    // Every even row from 0: image 0 is there, so numbers start at 0.
    let folder = images(&f, 0);
    let list = call(
        &f.session,
        "images.list",
        json!({ "sample": f.sample, "folder": folder }),
    );
    assert_eq!(list["first"], 0);
    assert_eq!(list["numbering"], "found");
    assert_eq!(list["events"][0]["row"], 0);
    // Asked to count from 1, image 0 is before the first event.
    let asked = call(
        &f.session,
        "images.list",
        json!({ "sample": f.sample, "folder": folder, "first": 1 }),
    );
    assert_eq!(asked["numbering"], "asked");
    assert_eq!(asked["past_end"], 1);
    assert_eq!(asked["events"][0]["row"], 1);
}

#[test]
fn reads_every_channel_of_an_image() {
    let f = workspace("read");
    let folder = images(&f, 1);
    let name = format!("{}_{:08}.tiff", SAMPLE.trim_end_matches(".fcs"), 5);
    let frame = match dispatch(
        &f.session,
        "images.read",
        json!({ "folder": folder, "file": name }),
    ) {
        Ok(Reply::Frame(frame)) => frame,
        other => panic!("{other:?}"),
    };
    assert_eq!(frame.header["kind"], "cell");
    assert_eq!(frame.header["width"], 4);
    assert_eq!(frame.header["height"], 3);
    assert_eq!(frame.header["channels"][1]["name"], "FSC");
    assert_eq!(frame.data.len(), 3 * 4 * 3 * 4);
    let value = |at: usize| f32::from_le_bytes(frame.data[at * 4..at * 4 + 4].try_into().unwrap());
    // Row 4 has image 5; channel 1, pixel 2.
    assert!((value(12 + 2) - (4.0 + 1.0 + 0.02)).abs() < 1e-5);
    assert!((frame.header["channels"][2]["max"].as_f64().unwrap() - (4.0 + 2.0 + 0.11)).abs() < 1e-5);
}

#[test]
fn refuses_what_is_not_an_image_of_the_folder() {
    let f = workspace("refuse");
    let folder = images(&f, 1);
    let read = |file: &str| {
        refused(
            &f.session,
            "images.read",
            json!({ "folder": folder, "file": file }),
        )
    };
    assert_eq!(read("../w.flowgo"), "invalid");
    assert_eq!(read("notes.txt"), "invalid");
    assert_eq!(read("Missing_00000001.tiff"), "image");
    let empty = f.dir.join("empty");
    fs::create_dir_all(&empty).unwrap();
    assert_eq!(
        refused(
            &f.session,
            "images.list",
            json!({ "sample": f.sample, "folder": empty })
        ),
        "not_found"
    );
    assert_eq!(
        refused(
            &f.session,
            "images.list",
            json!({ "sample": f.sample, "folder": folder, "limit": 0 })
        ),
        "invalid"
    );
}
