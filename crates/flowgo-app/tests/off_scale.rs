//! The live gate of cells too bright for the instrument in another stain,
//! on made-up cells whose state is known.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use flowgo_app::assistant::call_tool;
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
/// The usual light of a bright cell and how it spreads: far more than the
/// instrument can measure, and just what it still can.
const TOO_BRIGHT: (f64, f64) = (3.0e7, 0.8);
const ON_SCALE: (f64, f64) = (2.5e6, 0.02);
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
/// carry `light` of the stain, live and dead ones alike.
fn cells(seed: u64, bright: f64, (light, spread): (f64, f64)) -> Vec<Vec<f32>> {
    let mut rng = Rng(seed);
    let mut columns = vec![Vec::with_capacity(EVENTS); names().len()];
    for event in 0..EVENTS {
        let alive = rng.unit() < 0.5;
        let size = 4.0e6 * (0.15 * rng.normal()).exp();
        let dye = size * if alive { 0.0005 } else { 0.05 } * (0.3 * rng.normal()).exp();
        let glow = size * 0.01 * (0.2 * rng.normal()).exp();
        let stain = if rng.unit() < bright {
            light * (spread * rng.normal()).exp()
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
    plate_of(name, bright, TOO_BRIGHT, STAIN_ROW)
}

/// The same with bright cells of that light, and that row of the stain in
/// the matrix.
fn plate_of(name: &str, bright: [f64; 6], light: (f64, f64), row: [f64; DETECTORS]) -> Plate {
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
        write_fcs(&path, &well, &cells(at as u64 + 1, share, light));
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
    let values: Vec<f64> = [row, DYE, GLOW].concat();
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

/// The mark of a cell of a preview's row, if it has one.
fn mark(row: &Value, cell: usize) -> Option<&Value> {
    row["marks"].as_array()?.iter().find(|mark| mark["cell"] == cell)
}

#[test]
fn a_table_says_which_medians_rest_on_cells_off_scale() {
    let p = plate("table", [0.0, 0.3, 0.7, 0.1, 0.7, 0.0]);
    let median = |parameter: &str| json!({ "kind": "statistic", "path": [], "stat": "median", "parameter": parameter });
    let columns = json!([
        median("Comp-D5-A"),
        median("Comp-D2-A"),
        median("D5-A"),
        median("SSC-A")
    ]);
    let table = p.call("tables.create", json!({ "name": "Medians", "columns": columns }))["ids"][0].clone();
    let preview = p.call("tables.preview", json!({ "id": table }));
    let rows = preview["rows"].as_array().unwrap();
    // The stain and its detector alike; the dye and the scatter never.
    for (well, limit) in [(0, None), (1, Some(false)), (2, Some(true)), (3, None), (5, None)] {
        for (cell, judged) in [(0, true), (1, false), (2, true), (3, false)] {
            let mark = mark(&rows[well], cell);
            assert_eq!(
                mark.is_some(),
                judged && limit.is_some(),
                "{well} {cell} {mark:?}"
            );
            if let Some(mark) = mark {
                assert_eq!(mark.get("limit").is_some(), limit == Some(true), "{mark}");
            }
        }
    }
    let share = mark(&rows[1], 0).unwrap()["percent"].as_f64().unwrap();
    assert!((25.0..35.0).contains(&share), "{share}");
    assert_eq!(mark(&rows[2], 0).unwrap()["limit"], "at_least");
    assert!(preview["off_scale"].as_str().unwrap().contains('≥'), "{preview}");

    // A file has two columns beside each, and its numbers stay numbers.
    let path = p.dir.join("t.csv");
    p.call(
        "tables.export",
        json!({ "id": table, "path": path, "summary_rows": false }),
    );
    let text = fs::read_to_string(&path).unwrap();
    let lines: Vec<Vec<&str>> = text.lines().map(|line| line.split(',').collect()).collect();
    assert_eq!(
        lines[0],
        [
            "",
            "Median (Comp-D5-A)",
            "Median (Comp-D5-A) | Off scale %",
            "Median (Comp-D5-A) | Off scale limit",
            "Median (Comp-D2-A)",
            "Median (D5-A)",
            "Median (D5-A) | Off scale %",
            "Median (D5-A) | Off scale limit",
            "Median (SSC-A)",
        ]
    );
    assert!(lines[3][1].parse::<f64>().unwrap() > 1e6, "{lines:?}");
    assert_eq!(lines[3][3], "at least");
    assert_eq!(lines[2][3], "");

    // The math of a number says it too, and so does the assistant.
    let math = p.call(
        "math.table",
        json!({ "id": table, "sample": p.samples[2], "column": 0 }),
    );
    assert!(math["notes"].to_string().contains("this or higher"), "{math}");
    let page = call_tool(&p.session, "mcp", "preview_table", json!({ "id": table }));
    let page: Value = serde_json::from_str(&page.text).unwrap();
    let cell = page["rows"][2]["cells"][0].as_str().unwrap();
    assert!(cell.starts_with("≥ ") && cell.ends_with("% off scale)"), "{cell}");
    let stats = json!({ "sample": p.samples[2], "requests": [
        { "stat": "median", "parameter": p.position(p.samples[2], "Comp-D5-A") }, { "stat": "count" }] });
    let stats = call_tool(&p.session, "mcp", "compute_stats", stats);
    let stats: Value = serde_json::from_str(&stats.text).unwrap();
    assert_eq!(stats["off_scale"][0]["limit"], "at_least", "{stats}");
}

#[test]
fn a_ratio_is_a_limit_when_its_means_are() {
    let p = plate("ratio", [0.0, 0.7, 0.0, 0.0, 0.7, 0.7]);
    let map = "Well\tCells\tStain\nA1\tX\tC\nA2\tX\tS\nA3\tX\tS\nA4\tY\tS\nA5\tY\tC\nA6\tY\tT\n";
    p.call("platemap.apply", json!({ "text": map }));
    let columns = json!([{ "kind": "statistic", "path": [], "stat": "median", "parameter": "Comp-D5-A" }]);
    let conditions = json!({ "by": ["Cells", "Stain"], "compare": { "column": "Stain", "control": "C" } });
    let made = json!({ "name": "By condition", "columns": columns, "conditions": conditions });
    let table = p.call("tables.create", made)["ids"][0].clone();
    let preview = p.call("tables.preview", json!({ "id": table }));
    let rows = preview["rows"].as_array().unwrap();
    let limits: Vec<(&str, Value, Value)> = rows
        .iter()
        .map(|row| {
            let limit = |cell| mark(row, cell).map_or(Value::Null, |mark| mark["limit"].clone());
            (row["label"].as_str().unwrap(), limit(3), limit(6))
        })
        .collect();
    let (least, most, unsure) = (json!("at_least"), json!("at_most"), json!("unsure"));
    assert_eq!(
        limits,
        [
            ("X · C", Value::Null, Value::Null),
            // One of its two wells is enough.
            ("X · S", least.clone(), least.clone()),
            // A control against itself is 1 whatever it reads.
            ("Y · C", least.clone(), Value::Null),
            ("Y · S", Value::Null, most),
            ("Y · T", least, unsure),
        ],
        "{preview}"
    );
    let path = p.dir.join("c.csv");
    p.call("tables.export", json!({ "id": table, "path": path }));
    let text = fs::read_to_string(&path).unwrap();
    let header = text.lines().next().unwrap();
    assert!(header.ends_with("| Mean,Median (Comp-D5-A) | Off scale %,Median (Comp-D5-A) | Off scale limit,Median (Comp-D5-A) | SD,Median (Comp-D5-A) | n,Median (Comp-D5-A) | Ratio to control,Median (Comp-D5-A) | Ratio to control | Off scale limit"), "{header}");
    let math = json!({ "id": table, "column": 0, "part": "compare", "values": ["Y", "S"] });
    let math = p.call("math.condition", math);
    assert!(math["notes"].to_string().contains("this or lower"), "{math}");
}

#[test]
fn wells_with_many_cells_off_scale_are_worth_a_look() {
    let p = plate("look", [0.0, 0.1, 0.6, 0.0, 0.9, 0.0]);
    p.gate(&p.samples);
    let marked: Vec<u64> = p
        .call("gates.doubtful", json!({}))
        .as_array()
        .unwrap()
        .iter()
        .filter(|gate| gate["reason"].to_string().contains("off the instrument's scale"))
        .map(|gate| gate["sample"].as_u64().unwrap())
        .collect();
    assert_eq!(marked, [p.samples[2], p.samples[4]]);
    let checked = call_tool(&p.session, "mcp", "check_plate", json!({ "samples": p.samples }));
    let checked: Value = serde_json::from_str(&checked.text).unwrap();
    let resting = &checked["medians_resting_on_cells_off_scale"];
    assert_eq!(resting["count"], 2, "{checked}");
    // The one that is only a limit comes first.
    assert_eq!(resting["list"][0]["sample"], p.samples[4], "{resting}");
    assert_eq!(resting["list"][0]["stain"], "PE");
    assert!(
        resting["list"][0]["median"].as_str().unwrap().starts_with("≥ "),
        "{resting}"
    );
}

#[test]
fn a_median_that_hangs_on_the_unmixing_is_worth_a_look() {
    let p = plate_of("unsteady", [0.0, 0.6, 0.0, 0.1, 0.55, 0.0], ON_SCALE, STAIN);
    let report = p.gate(&p.samples);
    assert_eq!(report["off_scale"], json!([]), "{report}");
    // With 1% of the stain in the dye, live cells this bright would read as
    // dead. In the wells where few are bright, the median does not move.
    let marked = p.call("gates.doubtful", json!({}));
    let marked: Vec<(u64, &str)> = marked
        .as_array()
        .unwrap()
        .iter()
        .map(|gate| (gate["sample"].as_u64().unwrap(), gate["reason"].as_str().unwrap()))
        .filter(|(_, reason)| reason.contains("depends on the unmixing"))
        .collect();
    let samples: Vec<u64> = marked.iter().map(|(sample, _)| *sample).collect();
    assert_eq!(samples.len(), 2, "{marked:?}");
    assert!(samples.contains(&p.samples[1]) && samples.contains(&p.samples[4]));
    assert!(
        marked[0].1.contains("1% of PE more or less in the dye"),
        "{marked:?}"
    );
    // The two are one group for the assistant, whatever their numbers.
    let checked = call_tool(&p.session, "mcp", "check_plate", json!({ "samples": p.samples }));
    let checked: Value = serde_json::from_str(&checked.text).unwrap();
    let groups = checked["gates_to_look_at"]["groups"].as_array().unwrap();
    let group = groups
        .iter()
        .find(|group| group["reason"].to_string().contains("depends on the unmixing"))
        .unwrap();
    assert_eq!(group["count"], 2, "{checked}");
}

#[test]
fn cells_off_scale_count_as_positive_and_do_not_place_the_gate() {
    // X has a control on scale, Y the same cells but for a tenth off scale,
    // Z too few on scale.
    let p = plate("positive", [0.0, 0.3, 0.1, 0.3, 0.98, 0.3]);
    let map = "Well\tCells\tStain\nA1\tX\tC\nA2\tX\tS\nA3\tY\tC\nA4\tY\tS\nA5\tZ\tC\nA6\tZ\tS\n";
    p.call("platemap.apply", json!({ "text": map }));
    let conditions = json!({ "by": ["Cells", "Stain"], "compare": { "column": "Stain", "control": "C" } });
    let report = p.call(
        "gates.auto.positive",
        json!({ "samples": p.samples, "conditions": conditions, "path": [], "parameters": ["Comp-D5-A"] }),
    );
    assert_eq!(report["gated"], 4, "{report}");
    let controls = report["controls"].as_array().unwrap();
    let from = |at: usize| controls[at]["from"].as_f64().unwrap();
    assert_eq!(controls[0]["off_scale"], 0);
    assert!(controls[0]["reason"].is_null(), "{report}");
    let off = controls[1]["off_scale"].as_u64().unwrap();
    assert!((240..=360).contains(&off), "{off}");
    assert_eq!(controls[1]["events"].as_u64().unwrap() + off, EVENTS as u64);
    // The stained cells on scale are alike in all wells, so the gates are.
    assert!((from(1) / from(0) - 1.0).abs() < 0.3, "{} {}", from(0), from(1));
    let reason = controls[1]["reason"].as_str().unwrap();
    assert!(reason.contains("off the instrument's scale"), "{reason}");
    let skipped = report["skipped"].to_string();
    assert!(skipped.contains("cells on the instrument's scale"), "{skipped}");

    let share = |well: usize| {
        let tree = p.call("gates.tree", json!({ "sample": p.samples[well] }));
        let rows = tree["populations"].as_array().unwrap();
        rows[0]["of_parent"].as_f64().unwrap()
    };
    for (well, want) in [(0, 1.0), (1, 30.7), (2, 10.9), (3, 30.7)] {
        assert!((share(well) - want).abs() < 3.0, "well {well}: {}", share(well));
    }
    let tree = p.call("gates.tree", json!({ "sample": p.samples[3] }));
    let math = json!({ "sample": p.samples[3], "population": tree["populations"][0]["id"] });
    let math = p.call("math.gate", math);
    assert!(
        math["formula"].as_str().unwrap().contains("own cells on scale"),
        "{math}"
    );
}
