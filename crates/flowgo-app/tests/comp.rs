//! The compensation screen's commands, on control files made here with
//! known stains: from picking controls to a stored matrix, and back with
//! undo.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use serde_json::{Value, json};

/// A public FCS file of another instrument, with other detectors.
const OTHER: &str = "fortessa_fcs3.0_float_be.fcs";

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../flowgo-fcs/tests/data/public")
        .join(name)
}

fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "flowgo-comp-{name}-{}-{}",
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

/// Six detectors between two scatter parameters and the time. The first
/// two carry the names of their stains.
const NAMES: [&str; 9] = [
    "FSC-A", "SSC-A", "B1-A", "B2-A", "B3-A", "B4-A", "B5-A", "B6-A", "Time",
];
const LABELS: [Option<&str>; 9] = [
    None,
    None,
    Some("FITC-A"),
    Some("PE-A"),
    None,
    None,
    None,
    None,
    None,
];
const DETECTORS: usize = 6;
const EVENTS: usize = 6_000;

/// What the cells look like on their own.
const GLOW: [f64; DETECTORS] = [0.5, 0.6, 1.0, 0.8, 0.3, 0.1];
/// Row `i` is what stain `i` looks like in the six detectors.
const DYES: [[f64; DETECTORS]; 3] = [
    [1.0, 0.35, 0.1, 0.02, 0.0, 0.0],
    [0.04, 1.0, 0.5, 0.15, 0.03, 0.0],
    [0.0, 0.0, 0.02, 0.2, 1.0, 0.45],
];

/// Writes a little-endian FCS 3.1 file of 32-bit floats.
fn write_fcs(path: &Path, columns: &[Vec<f32>]) {
    let events = columns[0].len();
    let data_len = events * columns.len() * 4;
    let text = |data_start: usize| {
        let mut text = format!(
            "|$BEGINANALYSIS|0|$ENDANALYSIS|0|$BEGINSTEXT|0|$ENDSTEXT|0|$BEGINDATA|{:08}|$ENDDATA|{:08}|\
             $BYTEORD|1,2,3,4|$DATATYPE|F|$MODE|L|$NEXTDATA|0|$PAR|{}|$TOT|{}|$CYT|Test cytometer|",
            data_start,
            data_start + data_len - 1,
            NAMES.len(),
            events
        );
        for (at, name) in NAMES.iter().enumerate() {
            let n = at + 1;
            text.push_str(&format!("$P{n}B|32|$P{n}E|0,0|$P{n}N|{name}|$P{n}R|262144|"));
            if let Some(label) = LABELS[at] {
                text.push_str(&format!("$P{n}S|{label}|"));
            }
        }
        text
    };
    let data_start = 58 + text(0).len();
    let text = text(data_start);
    let mut bytes = format!(
        "FCS3.1    {:>8}{:>8}{:>8}{:>8}{:>8}{:>8}",
        58,
        58 + text.len() - 1,
        data_start,
        data_start + data_len - 1,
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

/// Cells of which `share` carry the stain `stain`, with some debris.
fn cells(seed: u64, stain: Option<usize>, share: f64) -> Vec<Vec<f32>> {
    let mut rng = Rng(seed);
    let mut columns = vec![Vec::with_capacity(EVENTS); NAMES.len()];
    for event in 0..EVENTS {
        let debris = rng.unit() < 0.08;
        let (size, grain, dim) = if debris {
            (
                4_000.0 + 1_200.0 * rng.normal(),
                2_500.0 + 800.0 * rng.normal(),
                0.15,
            )
        } else {
            (
                50_000.0 + 6_000.0 * rng.normal(),
                30_000.0 + 4_500.0 * rng.normal(),
                1.0,
            )
        };
        let own = dim * (300.0f64.ln() + 0.35 * rng.normal()).exp();
        let amount = match stain {
            Some(_) if !debris && rng.unit() < share => 15_000.0 * (0.4 * rng.normal()).exp(),
            _ => 0.0,
        };
        columns[0].push(size as f32);
        columns[1].push(grain as f32);
        for detector in 0..DETECTORS {
            let clean = own * GLOW[detector] + stain.map_or(0.0, |s| amount * DYES[s][detector]);
            columns[2 + detector].push((clean + (10.0 + 0.02 * clean) * rng.normal()) as f32);
        }
        columns[8].push(event as f32);
    }
    columns
}

struct Controls {
    session: Session,
    dir: PathBuf,
    fitc: u64,
    pe: u64,
    apc: u64,
    unstained: u64,
}

/// A workspace with three single-stain controls and an unstained one.
fn controls(name: &str) -> Controls {
    let dir = scratch(name);
    let files = [
        ("Tube 1.fcs", Some(0)),
        ("Tube 2.fcs", Some(1)),
        ("Tube 3.fcs", Some(2)),
        ("Tube 4.fcs", None),
    ];
    let mut paths = Vec::new();
    for (seed, (file, stain)) in files.iter().enumerate() {
        let path = dir.join(file);
        write_fcs(&path, &cells(seed as u64 + 1, *stain, 0.4));
        paths.push(path);
    }
    let session = Session::new(SessionConfig::under(dir.join("app")));
    call(
        &session,
        "workspace.create",
        json!({ "path": dir.join("w.flowgo") }),
    );
    let report = call(&session, "samples.add", json!({ "paths": paths }));
    let ids: Vec<u64> = report["added"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_u64().unwrap())
        .collect();
    assert_eq!(ids.len(), 4, "{report}");
    Controls {
        session,
        dir,
        fitc: ids[0],
        pe: ids[1],
        apc: ids[2],
        unstained: ids[3],
    }
}

impl Controls {
    /// The controls with the uses a person would give them.
    fn uses(&self) -> Value {
        json!([
            { "sample": self.fitc, "use": "stain" },
            { "sample": self.pe, "use": "stain" },
            { "sample": self.apc, "use": "stain", "stain": "APC" },
            { "sample": self.unstained, "use": "unstained" },
        ])
    }

    fn all(&self) -> Vec<u64> {
        vec![self.fitc, self.pe, self.apc, self.unstained]
    }
}

fn floats(value: &Value) -> Vec<f64> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect()
}

fn close(found: &[f64], expected: &[f64], tolerance: f64) {
    assert_eq!(found.len(), expected.len());
    for (at, (found, expected)) in found.iter().zip(expected).enumerate() {
        assert!(
            (found - expected).abs() <= tolerance,
            "value {at}: {found} is not within {tolerance} of {expected}"
        );
    }
}

#[test]
fn the_channels_of_the_controls_are_listed_with_their_stains() {
    let c = controls("channels");
    let reply = call(&c.session, "comp.channels", json!({ "samples": [c.pe] }));
    let names: Vec<&str> = reply["detectors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, &NAMES[2..8]);
    assert_eq!(reply["detectors"][0]["stain"], "FITC");
    assert_eq!(reply["detectors"][1]["stain"], "PE");
    assert_eq!(reply["detectors"][2]["stain"], Value::Null);
    assert_eq!(reply["method"], "compensation");
    assert_eq!(reply["cytometer"], "Test cytometer");
    assert_eq!(
        code(&c.session, "comp.channels", json!({ "samples": [999] })),
        "not_found"
    );
}

#[test]
fn controls_become_a_compensation_matrix_that_is_applied_and_undone() {
    let c = controls("compensation");
    let preview = call(
        &c.session,
        "comp.run",
        json!({ "controls": c.uses(), "method": "compensation" }),
    );
    assert_eq!(preview["problem"], Value::Null, "{preview}");
    let rows = preview["controls"].as_array().unwrap();
    assert_eq!(rows.len(), 4);
    // Each stain is found in its own detector, and named by the person or
    // else by the instrument.
    for (row, (detector, stain)) in rows.iter().zip([(0, "FITC"), (1, "PE"), (4, "APC")]) {
        assert_eq!(row["outcome"], "stain", "{row}");
        assert_eq!(row["detector"], detector);
        assert_eq!(row["stain"], stain);
        assert!(row["positive"].as_u64().unwrap() > 500, "{row}");
        assert!(row["separation"].as_f64().unwrap() > 20.0, "{row}");
    }
    assert_eq!(rows[3]["outcome"], "unstained");
    assert_eq!(rows[3]["reference"], true);
    assert_eq!(rows[0]["reference"], false);
    // The signature of a control covers every detector, peak at 1.
    close(&floats(&rows[1]["signal"]), &DYES[1], 0.03);
    close(&floats(&rows[3]["signal"]), &GLOW, 0.05);

    // One detector per stain: FITC in B1, PE in B2, APC in B5.
    let matrix = &preview["matrix"];
    assert_eq!(matrix["name"], "Compensation");
    assert_eq!(matrix["spectral"], false);
    assert_eq!(matrix["detectors"], json!(["B1-A", "B2-A", "B5-A"]));
    assert_eq!(matrix["outputs"][1]["name"], "Comp-B2-A");
    assert_eq!(matrix["outputs"][1]["label"], "PE");
    let expected: Vec<f64> = (0..3)
        .flat_map(|stain| [0usize, 1, 4].map(|detector| DYES[stain][detector]))
        .collect();
    close(&floats(&matrix["values"]), &expected, 0.02);

    // Nothing was stored by looking.
    assert_eq!(call(&c.session, "comp.list", json!({})), json!([]));
    let before = call(&c.session, "workspace.state", json!({}));

    let report = call(
        &c.session,
        "comp.apply",
        json!({
            "matrix": matrix,
            "samples": c.all(),
            "setup": { "controls": c.uses(), "autofluorescence": false },
        }),
    );
    assert_eq!(report["done"], true);
    assert_eq!(report["label"], "Apply matrix Compensation to 4 samples");
    assert_eq!(report["assigned"], json!(c.all()));
    assert_eq!(report["left_out"], json!([]));
    assert_eq!(report["state"]["undo"], "Apply matrix Compensation to 4 samples");
    let id = report["matrix"].as_u64().unwrap();

    let list = call(&c.session, "comp.list", json!({}));
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["id"], id);
    assert_eq!(list[0]["outputs"], json!(["FITC", "PE", "APC"]));
    assert_eq!(list[0]["samples"], json!(c.all()));
    let stored = call(&c.session, "comp.get", json!({ "id": id }));
    assert_eq!(&stored["matrix"], matrix);
    assert_eq!(stored["setup"]["controls"], c.uses());

    // One undo takes the matrix and its use away, and redo brings both back.
    let undone = call(&c.session, "history.undo", json!({}));
    assert_eq!(undone["done"], true);
    assert_eq!(call(&c.session, "comp.list", json!({})), json!([]));
    assert_eq!(code(&c.session, "comp.get", json!({ "id": id })), "not_found");
    assert_eq!(undone["state"]["undo"], before["undo"]);
    call(&c.session, "history.redo", json!({}));
    assert_eq!(call(&c.session, "comp.list", json!({})), list);

    // It is in the file: closing and opening the workspace keeps it.
    call(&c.session, "workspace.close", json!({}));
    call(
        &c.session,
        "workspace.open",
        json!({ "path": c.dir.join("w.flowgo") }),
    );
    assert_eq!(call(&c.session, "comp.list", json!({})), list);
    assert_eq!(call(&c.session, "comp.get", json!({ "id": id })), stored);
}

#[test]
fn unmixing_takes_the_autofluorescence_of_the_unstained_control_as_rows() {
    let c = controls("spectral");
    let uses = json!([
        { "sample": c.fitc, "use": "stain" },
        { "sample": c.apc, "use": "stain", "stain": "APC", "detector": "B5-A" },
        { "sample": c.unstained, "use": "unstained" },
    ]);
    let preview = call(
        &c.session,
        "comp.run",
        json!({ "controls": uses, "method": "spectral", "autofluorescence": true, "name": "Panel A" }),
    );
    assert_eq!(preview["problem"], Value::Null, "{preview}");
    let glow = &preview["autofluorescence"];
    let signatures = glow["signatures"].as_array().unwrap();
    assert!(!signatures.is_empty() && signatures.len() <= 4, "{glow}");
    assert_eq!(signatures[0]["label"], "AF 1");
    assert!(glow["events"].as_u64().unwrap() > 1_000);
    if signatures.len() == 1 {
        close(&floats(&signatures[0]["signal"]), &GLOW, 0.05);
    }

    let matrix = &preview["matrix"];
    assert_eq!(matrix["name"], "Panel A");
    assert_eq!(matrix["spectral"], true);
    assert_eq!(matrix["detectors"].as_array().unwrap().len(), DETECTORS);
    let outputs = matrix["outputs"].as_array().unwrap();
    assert_eq!(outputs.len(), 2 + signatures.len());
    assert_eq!(outputs[0]["label"], "FITC");
    assert_eq!(outputs[1]["label"], "APC");
    assert_eq!(outputs[2]["label"], "AF 1");
    let values = floats(&matrix["values"]);
    close(&values[..DETECTORS], &DYES[0], 0.03);
    close(&values[DETECTORS..2 * DETECTORS], &DYES[2], 0.03);

    // Without the option the matrix holds the stains only, and a
    // compensation matrix says why it cannot take the glow.
    let plain = call(
        &c.session,
        "comp.run",
        json!({ "controls": uses, "method": "spectral" }),
    );
    assert_eq!(plain["autofluorescence"], Value::Null);
    assert_eq!(plain["matrix"]["outputs"].as_array().unwrap().len(), 2);
    assert_eq!(plain["matrix"]["name"], "Unmixing");
    let narrow = call(
        &c.session,
        "comp.run",
        json!({ "controls": uses, "method": "compensation", "autofluorescence": true }),
    );
    assert_eq!(narrow["autofluorescence"], Value::Null);
    assert_eq!(narrow["notes"].as_array().unwrap().len(), 1);
}

#[test]
fn a_control_that_cannot_be_used_is_reported_and_the_rest_still_build() {
    let c = controls("failed");
    let dim = c.dir.join("Tube 5.fcs");
    write_fcs(&dim, &cells(9, None, 0.0));
    let added = call(&c.session, "samples.add", json!({ "paths": [dim] }));
    let dim = added["added"][0].as_u64().unwrap();
    let preview = call(
        &c.session,
        "comp.run",
        json!({
            "controls": [
                { "sample": c.fitc, "use": "stain" },
                { "sample": dim, "use": "stain", "stain": "BV421" },
                { "sample": c.unstained, "use": "unstained" },
            ],
            "method": "compensation",
        }),
    );
    let rows = preview["controls"].as_array().unwrap();
    assert_eq!(rows[1]["outcome"], "failed");
    let problem = rows[1]["problem"].as_str().unwrap();
    assert!(
        problem.ends_with('.') && problem.starts_with(char::is_uppercase),
        "{problem}"
    );
    assert_eq!(preview["matrix"]["outputs"].as_array().unwrap().len(), 1);

    // With no usable stain at all there is no matrix, and the reply says so.
    let none = call(
        &c.session,
        "comp.run",
        json!({
            "controls": [
                { "sample": dim, "use": "stain" },
                { "sample": c.unstained, "use": "unstained" },
            ],
            "method": "compensation",
        }),
    );
    assert_eq!(none["matrix"], Value::Null);
    assert!(none["problem"].as_str().unwrap().ends_with('.'));
    assert_eq!(none["controls"].as_array().unwrap().len(), 2);
}

#[test]
fn requests_that_make_no_sense_are_refused() {
    let c = controls("refused");
    let run = |controls: Value| json!({ "controls": controls, "method": "compensation" });
    assert_eq!(code(&c.session, "comp.run", run(json!([]))), "invalid");
    assert_eq!(
        code(
            &c.session,
            "comp.run",
            run(json!([{ "sample": 999, "use": "stain" }]))
        ),
        "not_found"
    );
    assert_eq!(
        code(
            &c.session,
            "comp.run",
            run(json!([{ "sample": c.pe, "use": "stain" }, { "sample": c.pe, "use": "unstained" }]))
        ),
        "invalid"
    );
    assert_eq!(
        code(
            &c.session,
            "comp.run",
            run(json!([{ "sample": c.pe, "use": "stain", "detector": "V9-A" }]))
        ),
        "invalid"
    );
    // A control of another instrument does not share the detectors.
    let other = call(&c.session, "samples.add", json!({ "paths": [fixture(OTHER)] }));
    let other = other["added"][0].as_u64().unwrap();
    assert_eq!(
        code(
            &c.session,
            "comp.run",
            run(json!([{ "sample": c.pe, "use": "stain" }, { "sample": other, "use": "unstained" }]))
        ),
        "invalid"
    );
    // A matrix that is not one is refused before anything is stored.
    let broken = json!({
        "name": "Broken", "spectral": false, "detectors": ["B1-A", "B2-A"],
        "outputs": [{ "detector": "B1-A" }, { "detector": "B2-A" }], "values": [1.0, 0.1, 0.2],
    });
    assert_eq!(
        code(
            &c.session,
            "comp.apply",
            json!({ "matrix": broken, "samples": [] })
        ),
        "invalid"
    );
    assert_eq!(code(&c.session, "comp.remove", json!({ "id": 5 })), "not_found");
    assert_eq!(
        code(
            &c.session,
            "comp.assign",
            json!({ "matrix": 5, "samples": [c.pe] })
        ),
        "not_found"
    );
    assert_eq!(call(&c.session, "comp.list", json!({})), json!([]));

    let closed = Session::new(SessionConfig::under(c.dir.join("other-app")));
    assert_eq!(code(&closed, "comp.list", json!({})), "no_workspace");
}

#[test]
fn matrices_are_given_to_samples_taken_away_and_deleted_with_undo() {
    let c = controls("assign");
    let other = call(&c.session, "samples.add", json!({ "paths": [fixture(OTHER)] }));
    let other = other["added"][0].as_u64().unwrap();
    let preview = call(
        &c.session,
        "comp.run",
        json!({ "controls": c.uses(), "method": "spectral" }),
    );
    let matrix = &preview["matrix"];

    // A sample without the matrix's detectors is left out, with the reason.
    let report = call(
        &c.session,
        "comp.apply",
        json!({ "matrix": matrix, "samples": [c.fitc, other, c.fitc] }),
    );
    assert_eq!(report["assigned"], json!([c.fitc]));
    assert_eq!(report["label"], "Apply matrix Unmixing to 1 sample");
    assert_eq!(report["left_out"][0]["sample"], other);
    assert!(report["left_out"][0]["reason"].as_str().unwrap().contains("B1-A"));
    let id = report["matrix"].as_u64().unwrap();
    // And when no sample fits, nothing is stored.
    assert_eq!(
        code(
            &c.session,
            "comp.apply",
            json!({ "matrix": matrix, "samples": [other] })
        ),
        "invalid"
    );
    assert_eq!(
        call(&c.session, "comp.list", json!({})).as_array().unwrap().len(),
        1
    );

    // Giving it to more samples changes only those that lack it.
    let more = call(
        &c.session,
        "comp.assign",
        json!({ "matrix": id, "samples": [c.fitc, c.pe, c.apc] }),
    );
    assert_eq!(more["assigned"], json!([c.pe, c.apc]));
    assert_eq!(more["label"], "Apply matrix Unmixing to 2 samples");
    let again = call(
        &c.session,
        "comp.assign",
        json!({ "matrix": id, "samples": [c.pe] }),
    );
    assert_eq!(again["done"], false);

    // Taking it away.
    let less = call(
        &c.session,
        "comp.assign",
        json!({ "matrix": null, "samples": [c.pe, c.unstained] }),
    );
    assert_eq!(less["assigned"], json!([c.pe]));
    assert_eq!(less["label"], "Remove the matrix from 1 sample");
    let list = call(&c.session, "comp.list", json!({}));
    assert_eq!(list[0]["samples"], json!([c.fitc, c.apc]));

    // Deleting the matrix leaves its samples without one, and one undo
    // brings back the matrix, what it was made from and who used it.
    let stored = call(&c.session, "comp.get", json!({ "id": id }));
    let gone = call(&c.session, "comp.remove", json!({ "id": id }));
    assert_eq!(gone["label"], "Delete matrix Unmixing");
    assert_eq!(gone["assigned"], json!([c.fitc, c.apc]));
    assert_eq!(call(&c.session, "comp.list", json!({})), json!([]));
    call(&c.session, "history.undo", json!({}));
    assert_eq!(call(&c.session, "comp.list", json!({})), list);
    assert_eq!(call(&c.session, "comp.get", json!({ "id": id })), stored);

    // A matrix can be stored without giving it to any sample.
    let kept = call(&c.session, "comp.apply", json!({ "matrix": matrix }));
    assert_eq!(kept["label"], "Save matrix Unmixing");
    assert_eq!(kept["assigned"], json!([]));
    assert_eq!(
        call(&c.session, "comp.list", json!({})).as_array().unwrap().len(),
        2
    );
}

/// A frame's header and its counts.
fn frame(session: &Session, arguments: Value) -> (Value, Vec<u32>) {
    match dispatch(session, "plot.frame", arguments) {
        Ok(Reply::Frame(frame)) => {
            let counts = frame
                .data
                .chunks_exact(4)
                .map(|bytes| u32::from_le_bytes(bytes.try_into().unwrap()))
                .collect();
            (frame.header, counts)
        }
        other => panic!("plot.frame gave {other:?}"),
    }
}

#[test]
fn plots_gates_and_statistics_read_the_matrix_of_a_sample() {
    let c = controls("derived");
    let own = NAMES.len();
    let scales = |sample: u64| {
        call(&c.session, "scales.list", json!({ "sample": sample }))
            .as_array()
            .unwrap()
            .clone()
    };
    // Without a matrix a sample has the parameters of its file and no more.
    assert_eq!(scales(c.fitc).len(), own);
    assert_eq!(
        code(
            &c.session,
            "plot.frame",
            json!({ "sample": c.fitc, "x": own, "y": 0 })
        ),
        "invalid"
    );

    let preview = call(
        &c.session,
        "comp.run",
        json!({ "controls": c.uses(), "method": "compensation" }),
    );
    let applied = call(
        &c.session,
        "comp.apply",
        json!({
            "matrix": preview["matrix"],
            "samples": [c.fitc, c.pe],
            "setup": { "controls": c.uses(), "autofluorescence": false },
        }),
    );
    assert_eq!(applied["assigned"], json!([c.fitc, c.pe]));

    // The compensated parameters follow the file's own, named as FlowJo
    // names them, labelled with their stain and shown like their detector.
    let rows = scales(c.fitc);
    assert_eq!(rows.len(), own + 3);
    for (at, (name, label, detector)) in [
        ("Comp-B1-A", "FITC", 2),
        ("Comp-B2-A", "PE", 3),
        ("Comp-B5-A", "APC", 6),
    ]
    .into_iter()
    .enumerate()
    {
        let row = &rows[own + at];
        assert_eq!(row["index"], own + at, "{row}");
        assert_eq!(row["name"], name);
        assert_eq!(row["label"], label);
        assert_eq!(row["stored"], false);
        assert_eq!(row["scale"], rows[detector]["scale"], "{row}");
    }
    // A sample without the matrix is as it was.
    assert_eq!(scales(c.apc).len(), own);

    // In the FITC control the PE detector is lit by FITC alone, and
    // compensation takes that away.
    let (raw_pe, comp_fitc, comp_pe) = (3, own, own + 1);
    let means = call(
        &c.session,
        "stats.compute",
        json!({ "sample": c.fitc, "requests": [
            { "stat": "mean", "parameter": raw_pe },
            { "stat": "mean", "parameter": comp_pe },
            { "stat": "mean", "parameter": comp_fitc },
        ] }),
    );
    let means = floats(&means["values"]);
    assert!(means[0] > 1_500.0, "{means:?}");
    assert!(means[1].abs() < means[0] / 4.0, "{means:?}");
    assert!(means[2] > 4_000.0, "{means:?}");

    // A plot of two compensated parameters holds every event.
    let (header, counts) = frame(
        &c.session,
        json!({ "sample": c.fitc, "x": comp_fitc, "y": comp_pe, "bins": 64 }),
    );
    assert_eq!(header["x"]["index"], comp_fitc);
    assert_eq!(header["x"]["name"], "Comp-B1-A");
    assert_eq!(header["x"]["label"], "FITC");
    assert_eq!(header["y"]["name"], "Comp-B2-A");
    assert_eq!(header["y"]["label"], "PE");
    assert_eq!(counts.iter().map(|c| u64::from(*c)).sum::<u64>(), EVENTS as u64);

    // The same gate on the detector and on the compensated parameter: the
    // FITC cells are in the first and not in the second.
    let gate = |name: &str, parameter: usize| {
        let report = call(
            &c.session,
            "gates.add",
            json!({ "sample": c.fitc, "name": name, "gate": {
                "type": "range", "x": parameter, "range": { "min": 1_000.0 }
            } }),
        );
        report["ids"][0].as_u64().unwrap()
    };
    let (lit, clean) = (gate("Lit", raw_pe), gate("PE+", comp_pe));
    let row = |id: u64| {
        call(&c.session, "gates.tree", json!({ "sample": c.fitc }))["populations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == id)
            .unwrap()
            .clone()
    };
    assert!(row(lit)["count"].as_u64().unwrap() > 1_800, "{}", row(lit));
    assert_eq!(row(clean)["parameters"], json!(["Comp-B2-A"]));
    assert!(row(clean)["count"].as_u64().unwrap() < 60, "{}", row(clean));
    let counted = row(clean)["count"].clone();

    // Without the matrix the compensated parameters are gone, and a gate on
    // one of them has no count until the matrix is back.
    call(
        &c.session,
        "comp.assign",
        json!({ "matrix": null, "samples": [c.fitc] }),
    );
    assert_eq!(scales(c.fitc).len(), own);
    let bare = row(clean);
    assert_eq!(bare["count"], Value::Null, "{bare}");
    assert!(bare["problem"].as_str().unwrap().contains("Comp-B2-A"), "{bare}");
    assert!(row(lit)["count"].as_u64().unwrap() > 1_800);
    call(&c.session, "history.undo", json!({}));
    assert_eq!(scales(c.fitc).len(), own + 3);
    assert_eq!(row(clean)["count"], counted);
}

#[test]
fn a_matrix_that_takes_gates_away_can_be_held_back() {
    let c = controls("held");
    let matrix = |name: &str, controls: Value| {
        let mut matrix = call(
            &c.session,
            "comp.run",
            json!({ "controls": controls, "method": "compensation" }),
        )["matrix"]
            .clone();
        matrix["name"] = json!(name);
        matrix
    };
    let mut fewer = c.uses();
    fewer
        .as_array_mut()
        .unwrap()
        .retain(|used| used["sample"] != c.pe);
    let (whole, fewer) = (matrix("Whole", c.uses()), matrix("Fewer", fewer));
    let both = json!([c.fitc, c.pe]);
    let first = call(
        &c.session,
        "comp.apply",
        json!({ "matrix": whole, "samples": both, "hold": true }),
    );
    assert_eq!(first["done"], true, "no gate, so nothing to hold for: {first}");
    let first = first["matrix"].clone();

    let gate = |sample: u64, name: &str, parent: Option<u64>, parameter: usize| {
        call(
            &c.session,
            "gates.add",
            json!({ "sample": sample, "name": name, "parent": parent, "gate": {
                "type": "range", "x": parameter, "range": { "min": -100_000.0 }
            } }),
        )["ids"][0]
            .as_u64()
            .unwrap()
    };
    // Comp-B2-A is the second result; the smaller matrix lacks it.
    for sample in [c.fitc, c.pe] {
        let cells = gate(sample, "Cells", None, 0);
        gate(sample, "Green", Some(cells), NAMES.len());
        let live = gate(sample, "Live", Some(cells), NAMES.len() + 1);
        if sample == c.pe {
            gate(sample, "Inner", Some(live), 0);
        }
    }
    let revision = || call(&c.session, "workspace.state", json!({}))["revision"].clone();
    let before = revision();

    // Held: the reply names the gate, and nothing was stored.
    let held = call(
        &c.session,
        "comp.apply",
        json!({ "matrix": fewer, "samples": both, "hold": true }),
    );
    assert_eq!(held["done"], false);
    assert_eq!(held["matrix"], Value::Null);
    assert_eq!(held["assigned"], json!([]));
    assert_eq!(
        held["held"]["gates"],
        json!([{ "gate": "Cells/Live", "parameters": ["Comp-B2-A"], "samples": 2 }])
    );
    assert_eq!(held["held"]["inside"], json!(["Cells/Live/Inner"]));
    assert_eq!(
        held["held"]["text"],
        "This takes away parameters that gates of 2 samples use. 1 gate would show no events: \
         Cells/Live (on Comp-B2-A, 2 samples). So would the 1 population that depends on it. \
         The gates stay stored, and work again once the parameters are back."
    );
    assert_eq!(revision(), before);

    // Taking the matrix off, or deleting it, takes the other gate too.
    for (command, arguments) in [
        ("comp.assign", json!({ "samples": both, "hold": true })),
        ("comp.remove", json!({ "id": first, "hold": true })),
    ] {
        let held = call(&c.session, command, arguments);
        assert_eq!(held["done"], false, "{command}");
        let gates: Vec<&str> = held["held"]["gates"]
            .as_array()
            .unwrap()
            .iter()
            .map(|gate| gate["gate"].as_str().unwrap())
            .collect();
        assert_eq!(gates, ["Cells/Green", "Cells/Live"], "{command}");
    }
    assert_eq!(revision(), before);

    // A matrix with the same results has nothing to hold for.
    let again = call(
        &c.session,
        "comp.apply",
        json!({ "matrix": whole, "samples": both, "hold": true }),
    );
    assert_eq!(again["done"], true);
    assert!(again.get("held").is_none());

    // Without `hold` the step goes through, and what is lost already is not
    // lost a second time.
    let done = call(
        &c.session,
        "comp.apply",
        json!({ "matrix": fewer, "samples": both }),
    );
    assert_eq!(done["done"], true);
    let gone = call(
        &c.session,
        "comp.assign",
        json!({ "samples": both, "hold": true }),
    );
    assert_eq!(gone["held"]["gates"].as_array().unwrap().len(), 1);
    assert_eq!(gone["held"]["gates"][0]["gate"], "Cells/Green");
}

#[test]
fn a_gate_that_loses_its_parameter_to_another_matrix_is_named() {
    let c = controls("lost");
    let matrix = |name: &str, controls: Value| {
        let mut matrix = call(
            &c.session,
            "comp.run",
            json!({ "controls": controls, "method": "compensation" }),
        )["matrix"]
            .clone();
        matrix["name"] = json!(name);
        matrix
    };
    let first = json!({ "matrix": matrix("First", c.uses()), "samples": [c.fitc] });
    call(&c.session, "comp.apply", first);
    // The same controls without the PE one, so without Comp-B2-A.
    let mut fewer = c.uses();
    fewer
        .as_array_mut()
        .unwrap()
        .retain(|used| used["sample"] != c.pe);
    let second = call(
        &c.session,
        "comp.apply",
        json!({ "matrix": matrix("Second", fewer) }),
    )["matrix"]
        .clone();

    let gate = |name: &str, parent: Option<u64>, parameter: usize| {
        call(
            &c.session,
            "gates.add",
            json!({ "sample": c.fitc, "name": name, "parent": parent, "gate": {
                "type": "range", "x": parameter, "range": { "min": -100_000.0 }
            } }),
        )["ids"][0]
            .as_u64()
            .unwrap()
    };
    let cells = gate("Cells", None, 0);
    let live = gate("Live", Some(cells), NAMES.len() + 1);
    let single = gate("Single", Some(live), 0);
    let inner = gate("Inner", Some(single), 1);

    let said = |command: &str, arguments: Value| match dispatch(&c.session, command, arguments) {
        Err(error) => {
            assert_eq!(error.code, "not_found", "{command}");
            error.message
        }
        Ok(reply) => panic!("{command} should fail, gave {reply:?}"),
    };
    let count = |population: u64| json!({ "population": population, "stat": "count" });
    let stats = |requests: Value| json!({ "sample": c.fitc, "requests": requests });
    let assign = |id: Value| {
        call(
            &c.session,
            "comp.assign",
            json!({ "matrix": id, "samples": [c.fitc] }),
        );
    };
    let sample = call(&c.session, "samples.list", json!({}))
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == c.fitc)
        .unwrap()["name"]
        .as_str()
        .unwrap()
        .to_owned();

    // Every way to ask for the gate, or for one inside it, names the gate,
    // the parameter and both matrices.
    assign(second);
    let lost = "This sample has no parameter named Comp-B2-A. \
                It is a result of the matrix First, and this sample uses Second.";
    let of_live = format!("Live cannot be shown on {sample}. {lost}");
    let of_inner = format!(
        "Inner cannot be shown on {sample}. It depends on the gate Live, which is on Comp-B2-A. {lost}"
    );
    assert_eq!(said("stats.compute", stats(json!([count(live)]))), of_live);
    assert_eq!(
        said("stats.compute", stats(json!([count(cells), count(inner)]))),
        of_inner
    );
    let of = json!({ "population": cells, "stat": "freq_of", "of": live });
    assert_eq!(said("stats.compute", stats(json!([of]))), of_live);
    assert_eq!(
        said(
            "math.stat",
            json!({ "sample": c.fitc, "population": live, "stat": "count" })
        ),
        of_live
    );
    assert_eq!(
        said(
            "plot.frame",
            json!({ "sample": c.fitc, "x": 0, "y": 1, "population": inner })
        ),
        of_inner
    );
    let tree = call(&c.session, "gates.tree", json!({ "sample": c.fitc }));
    let rows = tree["populations"].as_array().unwrap();
    assert_eq!(rows[0]["count"], EVENTS as u64);
    assert_eq!(rows[1]["problem"], lost);
    assert_eq!(
        rows[3]["problem"],
        format!("It depends on the gate Live, which is on Comp-B2-A. {lost}")
    );

    // A table keeps the columns that can still be counted.
    let column = |path: &[&str]| json!({ "kind": "statistic", "path": path, "stat": "count" });
    let id = call(&c.session, "tables.create", json!({}))["ids"][0].clone();
    let columns = [column(&["Cells"]), column(&["Cells", "Live"])];
    call(
        &c.session,
        "tables.update",
        json!({ "id": id, "table": { "name": "Counts", "columns": columns } }),
    );
    let preview = call(&c.session, "tables.preview", json!({ "id": id }));
    assert!(
        preview["problems"].as_array().unwrap().contains(&json!(of_live)),
        "{preview}"
    );
    let row = preview["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["sample"] == c.fitc)
        .unwrap();
    assert_eq!(row["cells"], json!([EVENTS.to_string(), ""]), "{preview}");

    // Without any matrix the sentence says so.
    assign(Value::Null);
    let bare = said("stats.compute", stats(json!([count(live)])));
    assert!(
        bare.ends_with("It is a result of the matrix First, and this sample has no matrix."),
        "{bare}"
    );
}
