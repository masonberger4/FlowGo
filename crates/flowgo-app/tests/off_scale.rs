//! The live gate of cells too bright for the instrument in another stain,
//! on made-up cells whose state is known.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use serde_json::{Value, json};

const DETECTORS: usize = 6;
const EVENTS: usize = 3_000;
/// The light of the viability dye, of the cells themselves and of the stain
/// in each detector.
const DYE: [f64; DETECTORS] = [0.6, 1.0, 0.7, 0.2, 0.05, 0.0];
const GLOW: [f64; DETECTORS] = [1.0, 0.7, 0.4, 0.3, 0.2, 0.1];
const STAIN: [f64; DETECTORS] = [0.0, 0.0, 0.0, 0.25, 1.0, 0.005];
/// The matrix's row of the stain, off by as little as a real one.
const STAIN_ROW: [f64; DETECTORS] = [0.01, 0.02, 0.02, 0.25, 1.0, 0.005];
/// Area per height, and the height at which the instrument clips.
const LENGTH: f64 = 50.0;
const CLIP: f64 = 62_000.0;

/// Repeatable random numbers.
struct Rng(u64);

impl Rng {
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (((z ^ (z >> 31)) >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }

    fn normal(&mut self) -> f64 {
        (-2.0 * self.unit().ln()).sqrt() * (std::f64::consts::TAU * self.unit()).cos()
    }
}

fn names() -> Vec<String> {
    let detectors = |ending: &'static str| (1..=DETECTORS).map(move |d| format!("D{d}-{ending}"));
    ["FSC-A", "FSC-H", "SSC-A"]
        .map(str::to_owned)
        .into_iter()
        .chain(detectors("A"))
        .chain(detectors("H"))
        .chain(["Alive".to_owned(), "Time".to_owned()])
        .collect()
}

/// Cells of which half are dead. In a stained well `bright` of the cells
/// carry far more of the stain than the instrument can measure, live and
/// dead ones alike.
fn cells(seed: u64, bright: f64) -> Vec<Vec<f32>> {
    let mut rng = Rng(seed);
    let mut columns = vec![Vec::with_capacity(EVENTS); names().len()];
    for event in 0..EVENTS {
        let alive = rng.unit() < 0.5;
        let size = 4.0e6 * (0.15 * rng.normal()).exp();
        let dye = size * if alive { 0.0005 } else { 0.05 } * (0.3 * rng.normal()).exp();
        let glow = size * 0.01 * (0.2 * rng.normal()).exp();
        let stain = if rng.unit() < bright {
            3.0e7 * (0.8 * rng.normal()).exp()
        } else {
            1.0e4 * (0.5 * rng.normal()).exp()
        };
        let forward = 7.0e6 * (0.1 * rng.normal()).exp();
        columns[0].push(forward as f32);
        columns[1].push((forward / 150.0 * (1.0 + 0.01 * rng.normal())) as f32);
        columns[2].push(size as f32);
        for d in 0..DETECTORS {
            let clean = dye * DYE[d] + glow * GLOW[d] + stain * STAIN[d];
            let light = clean + (300.0 + 0.02 * clean) * rng.normal();
            let height = light / LENGTH;
            // A clipped pulse still gets longer, so its area grows slowly.
            let over = (height / CLIP).max(1.0).ln().sqrt();
            let area = light.min(CLIP * LENGTH) * (1.0 + over);
            columns[3 + d].push(area as f32);
            columns[3 + DETECTORS + d].push(height.min(CLIP + 200.0 * rng.normal()) as f32);
        }
        columns[3 + 2 * DETECTORS].push(f32::from(u8::from(alive)));
        columns[4 + 2 * DETECTORS].push(event as f32);
    }
    columns
}

/// Writes a little-endian FCS 3.1 file of 32-bit floats.
fn write_fcs(path: &Path, well: &str, columns: &[Vec<f32>]) {
    let events = columns[0].len();
    let data_len = events * columns.len() * 4;
    let names = names();
    let text = |start: usize| {
        let mut text = format!(
            "|$BEGINANALYSIS|0|$ENDANALYSIS|0|$BEGINSTEXT|0|$ENDSTEXT|0|$BEGINDATA|{start:08}|$ENDDATA|{:08}|\
             $BYTEORD|1,2,3,4|$DATATYPE|F|$MODE|L|$NEXTDATA|0|$PAR|{}|$TOT|{events}|$CYT|Test cytometer|\
             $PLATEID|Plate_001|$WELLID|{well}|",
            start + data_len - 1,
            names.len(),
        );
        for (at, name) in names.iter().enumerate() {
            let n = at + 1;
            let range: u64 = if name.ends_with("-A") { 1 << 31 } else { 65_536 };
            text.push_str(&format!("$P{n}B|32|$P{n}E|0,0|$P{n}N|{name}|$P{n}R|{range}|"));
        }
        text
    };
    let start = 58 + text(0).len();
    let text = text(start);
    let mut bytes = format!(
        "FCS3.1    {:>8}{:>8}{:>8}{:>8}{:>8}{:>8}",
        58,
        58 + text.len() - 1,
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

struct Plate {
    session: Session,
    dir: PathBuf,
    samples: Vec<u64>,
}

impl Drop for Plate {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Plate {
    fn call(&self, command: &str, arguments: Value) -> Value {
        call(&self.session, command, arguments)
    }

    fn position(&self, sample: u64, name: &str) -> usize {
        let scales = self.call("scales.list", json!({ "sample": sample }));
        let mut rows = scales.as_array().unwrap().iter();
        rows.position(|row| row["name"] == name)
            .unwrap_or_else(|| panic!("no {name}"))
    }

    fn gate(&self, samples: &[u64]) -> Value {
        let at = |name| self.position(samples[0], name);
        self.call(
            "gates.auto.plate",
            json!({ "like": samples[0], "samples": samples, "steps": [
                { "kind": "cells", "x": at("FSC-A"), "y": at("SSC-A") },
                { "kind": "live", "x": at("Comp-D2-A"), "y": at("SSC-A") },
            ] }),
        )
    }

    fn live(&self, sample: u64) -> (u64, String) {
        let tree = self.call("gates.tree", json!({ "sample": sample }));
        let rows = tree["populations"].as_array().unwrap();
        let live = rows.iter().find(|row| row["name"] == "Live").unwrap();
        assert!(live["count"].is_u64(), "{live}");
        (live["id"].as_u64().unwrap(), live["parent"].to_string())
    }

    /// Of the cells off scale, the shares of the live and of the dead ones
    /// that Live keeps.
    fn kept(&self, sample: u64) -> [f64; 2] {
        let (live, _) = self.live(sample);
        let height = self.position(sample, "D5-H");
        let alive = self.position(sample, "Alive");
        let mut counts = Vec::new();
        for parent in [Some(live), None] {
            let name = format!("Off {parent:?}");
            let made = self.call(
                "gates.add",
                json!({ "sample": sample, "name": name, "parent": parent,
                        "gate": { "type": "range", "x": height, "range": { "min": 58_100.0 } } }),
            );
            let found = self.call(
                "stats.compute",
                json!({ "sample": sample, "requests": [
                    { "population": made["ids"][0], "stat": "count" },
                    { "population": made["ids"][0], "stat": "mean", "parameter": alive }] }),
            );
            let value = |at: usize| found["values"][at].as_f64().unwrap_or(0.0);
            counts.push([value(0) * value(1), value(0) * (1.0 - value(1))]);
        }
        assert!(counts[1].iter().all(|count| *count > 100.0), "{counts:?}");
        [counts[0][0] / counts[1][0], counts[0][1] / counts[1][1]]
    }
}

fn call(session: &Session, command: &str, arguments: Value) -> Value {
    match dispatch(session, command, arguments) {
        Ok(Reply::Json(value)) => value,
        Ok(_) => panic!("{command} did not answer with JSON"),
        Err(error) => panic!("{command}: {}", error.message),
    }
}

/// Six wells of one plate, unmixed. `bright` is the share of cells too
/// bright for the instrument in each well.
fn plate(name: &str, bright: [f64; 6]) -> Plate {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "flowgo-off-scale-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let mut paths = Vec::new();
    for (at, share) in bright.into_iter().enumerate() {
        let well = format!("A{:02}", at + 1);
        let path = dir.join(format!("{well}.fcs"));
        write_fcs(&path, &well, &cells(at as u64 + 1, share));
        paths.push(path);
    }
    let session = Session::new(SessionConfig::under(dir.join("app")));
    call(
        &session,
        "workspace.create",
        json!({ "path": dir.join("w.flowgo") }),
    );
    let report = call(&session, "samples.add", json!({ "paths": paths }));
    let samples: Vec<u64> = serde_json::from_value(report["added"].clone()).unwrap();
    let detectors: Vec<String> = (1..=DETECTORS).map(|d| format!("D{d}-A")).collect();
    let values: Vec<f64> = [STAIN_ROW, DYE, GLOW].concat();
    call(
        &session,
        "comp.apply",
        json!({ "samples": samples, "matrix": {
            "name": "Unmixing", "spectral": true, "detectors": detectors, "values": values,
            "outputs": [
                { "detector": "D5-A", "label": "PE" },
                { "detector": "D2-A", "label": "Live/Dead" },
                { "detector": "D1-A", "label": "AF 1" },
            ] } }),
    );
    Plate {
        session,
        dir,
        samples,
    }
}

#[test]
fn cells_too_bright_to_unmix_are_told_live_from_dead_on_the_dyes_own_detectors() {
    let p = plate("own", [0.0, 0.3, 0.3, 0.0, 0.3, 0.3]);
    let report = p.gate(&p.samples);
    assert_eq!(report["gated"], 6, "{report}");
    let off = &report["off_scale"][0];
    assert_eq!(off["detectors"], json!(["D5-A"]), "{report}");
    assert_eq!(off["samples"], 4);
    let read_on: Vec<String> = serde_json::from_value(off["read_on"].clone()).unwrap();
    assert!(read_on.contains(&"D2-A".to_owned()), "{read_on:?}");
    assert!(
        !read_on.contains(&"D4-A".to_owned()) && !read_on.contains(&"D5-A".to_owned()),
        "{read_on:?}"
    );
    let name = off["parameter"].as_str().unwrap();
    assert_eq!(name, "Live/Dead, off-scale cells corrected");

    // The gates are on an ordinary derived parameter, one step of undo.
    let derived = p.call("derived.list", json!({}));
    assert_eq!(derived[0]["name"], name);
    assert_eq!(derived[0]["samples"], 6);
    let (live, _) = p.live(p.samples[1]);
    let math = p.call("math.gate", json!({ "sample": p.samples[1], "population": live }));
    let told = math.to_string();
    assert!(told.contains("Cells off scale"), "{told}");
    assert!(told.contains("too bright to unmix"), "{told}");

    for sample in [p.samples[1], p.samples[4]] {
        let [alive, dead] = p.kept(sample);
        assert!(alive > 0.9 && dead < 0.05, "live {alive}, dead {dead}");
    }
}

#[test]
fn a_second_plate_uses_the_same_corrected_dye() {
    let p = plate("again", [0.3, 0.3, 0.0, 0.3, 0.3, 0.0]);
    let first = p.gate(&p.samples[..3]);
    let second = p.gate(&p.samples[3..]);
    assert_eq!(
        first["off_scale"][0]["parameter"],
        second["off_scale"][0]["parameter"]
    );
    assert_eq!(p.call("derived.list", json!({})).as_array().unwrap().len(), 1);
    let [alive, dead] = p.kept(p.samples[3]);
    assert!(alive > 0.9 && dead < 0.05, "live {alive}, dead {dead}");
}

#[test]
fn undo_takes_the_gates_and_the_corrected_dye_away_in_one_step() {
    let p = plate("undo", [0.0, 0.3, 0.0, 0.0, 0.0, 0.0]);
    p.gate(&p.samples);
    p.call("history.undo", json!({}));
    assert_eq!(p.call("derived.list", json!({})), json!([]));
    let tree = p.call("gates.tree", json!({ "sample": p.samples[1] }));
    assert_eq!(tree["populations"], json!([]));
}

#[test]
fn a_plate_on_scale_is_gated_on_the_unmixed_dye() {
    let p = plate("none", [0.0; 6]);
    let report = p.gate(&p.samples);
    assert_eq!(report["off_scale"], json!([]));
    assert_eq!(p.call("derived.list", json!({})), json!([]));
}

#[test]
fn flowjo_gets_the_live_gate_on_the_unmixed_dye_and_is_told() {
    let p = plate("flowjo", [0.0, 0.3, 0.0, 0.0, 0.0, 0.0]);
    p.gate(&p.samples);
    let whole = p.dir.join("whole.wsp");
    let saved = p.call("flowjo.save", json!({ "path": whole }));
    let notes = saved["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 1, "{notes:?}");
    let note = notes[0].as_str().unwrap();
    assert!(
        note.contains("on Comp-D2-A") && note.contains(": Live."),
        "{note}"
    );

    // Where no cell is off scale the counts are the same after the trip.
    let session = Session::new(SessionConfig::under(p.dir.join("back")));
    let report = call(
        &session,
        "flowjo.import",
        json!({ "path": whole, "target": p.dir.join("back.flowgo") }),
    );
    let count = |session: &Session, sample: &Value| {
        let tree = call(session, "gates.tree", json!({ "sample": sample }));
        tree["populations"][1]["count"].clone()
    };
    for at in [0, 2, 3] {
        let was = count(&p.session, &json!(p.samples[at]));
        assert!(was.as_u64().unwrap() > 1_000);
        assert_eq!(was, count(&session, &report["added"][at]));
    }
}
