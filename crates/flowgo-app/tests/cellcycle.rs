//! Cell cycle analysis of a population through `platforms.cellcycle`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::PathBuf;

use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use flowgo_fcs::write::{FcsWriter, WriteParameter};
use serde_json::{Value, json};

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

/// Deterministic normal values (xorshift64* and Box-Muller).
struct Rng(u64);

impl Rng {
    fn uniform(&mut self) -> f64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
    }

    fn normal(&mut self) -> f64 {
        let u = self.uniform().max(1e-300);
        (-2.0 * u.ln()).sqrt() * (2.0 * std::f64::consts::PI * self.uniform()).cos()
    }
}

/// A workspace with one sample whose DNA parameter (position 1) holds 60%
/// G1 at 50,000, 25% S and 15% G2 at 100,000, all at a CV of 4%, plus 5%
/// debris under 15,000; and the sample's id.
fn workspace(name: &str) -> (Session, PathBuf, u64) {
    let dir = std::env::temp_dir().join(format!("flowgo-cellcycle-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("dna.fcs");
    let parameters = [
        WriteParameter::new("FSC-A".to_owned(), 262_144.0),
        WriteParameter::new("DAPI-A".to_owned(), 262_144.0),
    ];
    let mut rng = Rng(11);
    let mut events = Vec::new();
    for _ in 0..60_000 {
        let r = rng.uniform();
        let dna = if r < 0.60 {
            50_000.0 * (1.0 + 0.04 * rng.normal())
        } else if r < 0.85 {
            (50_000.0 + 50_000.0 * rng.uniform()) * (1.0 + 0.04 * rng.normal())
        } else {
            100_000.0 * (1.0 + 0.04 * rng.normal())
        };
        events.push(dna);
    }
    for _ in 0..3_000 {
        events.push(15_000.0 * rng.uniform());
    }
    let mut writer = FcsWriter::new(
        fs::File::create(&path).unwrap(),
        &parameters,
        events.len() as u64,
        &[],
    )
    .unwrap();
    for dna in &events {
        writer.write_event(&[50_000.0, *dna as f32]).unwrap();
    }
    writer.finish().unwrap();

    let session = Session::new(SessionConfig::under(dir.join("app")));
    call(
        &session,
        "workspace.create",
        json!({ "path": dir.join("w.flowgo") }),
    );
    let report = call(&session, "samples.add", json!({ "paths": [path] }));
    let sample = report["added"][0].as_u64().unwrap_or_else(|| panic!("{report}"));
    (session, dir, sample)
}

fn close(what: &str, got: &Value, want: f64, tol: f64) {
    let got = got.as_f64().unwrap_or_else(|| panic!("{what}: {got}"));
    assert!(
        (got - want).abs() <= tol,
        "{what}: got {got}, want {want} ± {tol}"
    );
}

#[test]
fn both_models_find_the_phases() {
    let (session, dir, sample) = workspace("models");
    let djf = call(
        &session,
        "platforms.cellcycle",
        json!({ "sample": sample, "parameter": 1, "model": "dean_jett_fox", "bins": 1024 }),
    );
    assert_eq!(djf["parameter_name"], "DAPI-A");
    assert_eq!(djf["events"], 63_000);
    close("G1 %", &djf["g1"]["percent"], 60.0, 1.5);
    close("S %", &djf["s_percent"], 25.0, 1.5);
    close("G2 %", &djf["g2"]["percent"], 15.0, 1.5);
    close("G1 mean", &djf["g1"]["mean"], 50_000.0, 400.0);
    close("G1 CV", &djf["g1"]["cv"], 4.0, 0.4);
    assert_eq!(djf["counts"].as_array().unwrap().len(), 1024);
    assert_eq!(djf["curve_s"].as_array().unwrap().len(), 1024);

    let watson = call(
        &session,
        "platforms.cellcycle",
        json!({ "sample": sample, "parameter": 1, "g2_g1_ratio": 2.0, "equal_cv": true }),
    );
    assert_eq!(watson["model"], "watson");
    assert_eq!(watson["counts"].as_array().unwrap().len(), 512);
    close("ratio", &watson["g2_g1_ratio"], 2.0, 1e-9);
    close("G1 %", &watson["g1"]["percent"], 60.0, 4.0);
    close("G2 %", &watson["g2"]["percent"], 15.0, 4.5);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_population_is_analysed_alone() {
    let (session, dir, sample) = workspace("population");
    // A gate that leaves out the debris.
    let gate = call(
        &session,
        "gates.add",
        json!({ "sample": sample, "name": "Nuclei", "gate": { "type": "range", "x": 1, "range": { "min": 20_000.0 } } }),
    );
    let nuclei = gate["ids"][0].as_u64().unwrap();
    let result = call(
        &session,
        "platforms.cellcycle",
        json!({ "sample": sample, "population": nuclei, "parameter": 1, "model": "dean_jett_fox" }),
    );
    let events = result["events"].as_u64().unwrap();
    assert!((59_000..=60_000).contains(&events), "{events}");
    let debris: f64 = result["counts"].as_array().unwrap()[..30]
        .iter()
        .map(|c| c.as_f64().unwrap())
        .sum();
    assert_eq!(debris, 0.0);
    close("S %", &result["s_percent"], 25.0, 1.5);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn bad_settings_are_refused() {
    let (session, dir, sample) = workspace("refused");
    let ask = |extra: Value| {
        let mut arguments = json!({ "sample": sample, "parameter": 1 });
        for (key, value) in extra.as_object().unwrap() {
            arguments[key] = value.clone();
        }
        refused(&session, "platforms.cellcycle", arguments)
    };
    assert_eq!(ask(json!({ "bins": 0 })), "invalid");
    assert_eq!(ask(json!({ "bins": 100_000 })), "invalid");
    assert_eq!(ask(json!({ "min": 10.0, "max": 5.0 })), "invalid");
    // G1 near the top of the scale leaves no room for G2.
    assert_eq!(ask(json!({ "max": 70_000.0 })), "invalid");
    assert_eq!(
        ask(json!({ "parameter": 9 })),
        refused(
            &session,
            "scales.fit",
            json!({ "sample": sample, "parameter": 9, "type": "linear" })
        )
    );
    let _ = fs::remove_dir_all(dir);
}
