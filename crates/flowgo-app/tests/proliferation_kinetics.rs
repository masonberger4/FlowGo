//! Proliferation and kinetics of a population through
//! `platforms.proliferation` and `platforms.kinetics`.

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

/// Shares of generations 0 to 4 in the test sample.
const SHARES: [f64; 5] = [0.10, 0.20, 0.30, 0.25, 0.15];

/// A workspace with one sample of 50,000 events. Parameters: Time (stored
/// 0 to 1,000 units, `$TIMESTEP` 0.1, so 0 to 100 s), CFSE-A (generation
/// `i` at 100,000 / 2^i, CV 20%, in the shares above) and Ca-A (1,000 before
/// 50 s, 5,000 after, CV 10%).
fn workspace(name: &str) -> (Session, PathBuf, u64) {
    let dir = std::env::temp_dir().join(format!("flowgo-prolif-kin-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("dye.fcs");
    let parameters = [
        WriteParameter::new("Time".to_owned(), 1_024.0),
        WriteParameter::new("CFSE-A".to_owned(), 262_144.0),
        WriteParameter::new("Ca-A".to_owned(), 262_144.0),
    ];
    let keywords = [("$TIMESTEP".to_owned(), "0.1".to_owned())];
    let n = 50_000;
    let mut writer = FcsWriter::new(fs::File::create(&path).unwrap(), &parameters, n, &keywords).unwrap();
    let mut rng = Rng(7);
    let sd = (1.0_f64 + 0.2 * 0.2).ln().sqrt();
    for i in 0..n {
        let r = rng.uniform();
        let mut acc = 0.0;
        let generation = SHARES
            .iter()
            .position(|s| {
                acc += s;
                r < acc
            })
            .unwrap_or(4);
        let cfse = 100_000.0 / 2f64.powi(generation as i32) * (sd * rng.normal()).exp();
        let t = i as f64 * 1_000.0 / n as f64;
        let ca = if t < 500.0 { 1_000.0 } else { 5_000.0 } * (1.0 + 0.1 * rng.normal());
        writer.write_event(&[t as f32, cfse as f32, ca as f32]).unwrap();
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
fn proliferation_finds_the_generations() {
    let (session, dir, sample) = workspace("prolif");
    let result = call(
        &session,
        "platforms.proliferation",
        json!({ "sample": sample, "parameter": 1, "peaks": 5 }),
    );
    assert_eq!(result["parameter_name"], "CFSE-A");
    assert_eq!(result["events"], 50_000);
    let generations = result["generations"].as_array().unwrap();
    assert_eq!(generations.len(), 5);
    for (g, share) in generations.iter().zip(SHARES) {
        close("share", &g["percent"], share * 100.0, 2.5);
    }
    close("ratio", &result["ratio"], 0.5, 0.03);
    close("CV", &result["cv"], 20.0, 3.0);
    close("generation 0", &generations[0]["mean"], 100_000.0, 8_000.0);
    // Division index from the known shares: Σ i·s_i/2^i ÷ Σ s_i/2^i.
    let start: f64 = SHARES
        .iter()
        .enumerate()
        .map(|(i, s)| s / 2f64.powi(i as i32))
        .sum();
    let divisions: f64 = SHARES
        .iter()
        .enumerate()
        .map(|(i, s)| i as f64 * s / 2f64.powi(i as i32))
        .sum();
    close(
        "division index",
        &result["division_index"],
        divisions / start,
        0.12,
    );
    assert_eq!(result["counts"].as_array().unwrap().len(), 256);
    assert_eq!(result["curves"].as_array().unwrap().len(), 5);

    // Fixed ratio and CV are kept.
    let fixed = call(
        &session,
        "platforms.proliferation",
        json!({ "sample": sample, "parameter": 1, "ratio": 0.5, "cv": 20.0, "bins": 512 }),
    );
    close("fixed ratio", &fixed["ratio"], 0.5, 1e-9);
    close("fixed CV", &fixed["cv"], 20.0, 1e-9);
    assert_eq!(fixed["counts"].as_array().unwrap().len(), 512);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn kinetics_follows_time_in_seconds() {
    let (session, dir, sample) = workspace("kinetics");
    let result = call(
        &session,
        "platforms.kinetics",
        json!({ "sample": sample, "parameter": 2, "bins": 100, "ranges": [[0.0, 45.0], [55.0, 100.0]] }),
    );
    assert_eq!(result["parameter_name"], "Ca-A");
    assert_eq!(result["time_name"], "Time");
    let span = result["span"].as_array().unwrap();
    close("span start", &span[0], 0.0, 0.01);
    close("span end", &span[1], 100.0, 0.1);
    assert_eq!(result["values"].as_array().unwrap().len(), 100);
    let before = &result["ranges"][0];
    let after = &result["ranges"][1];
    close("median before", &before["mean_y"], 1_000.0, 20.0);
    close("median after", &after["mean_y"], 5_000.0, 100.0);
    close("dt", &after["dt"], 45.0, 1e-9);

    // Percent over the 95th percentile of the first 40 s.
    let over = call(
        &session,
        "platforms.kinetics",
        json!({
            "sample": sample, "parameter": 2, "bins": 50,
            "statistic": "percent_over_threshold",
            "threshold_percentile": 95.0, "threshold_range": [0.0, 40.0],
            "smoothing": "moving_average", "half_width": 1,
            "ranges": [[60.0, 100.0]]
        }),
    );
    close("threshold", &over["threshold"], 1_165.0, 40.0);
    close("percent over", &over["ranges"][0]["mean_y"], 100.0, 0.5);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_population_is_followed_alone() {
    let (session, dir, sample) = workspace("population");
    let gate = call(
        &session,
        "gates.add",
        json!({ "sample": sample, "name": "Late", "gate": { "type": "range", "x": 0, "range": { "min": 500.0 } } }),
    );
    let late = gate["ids"][0].as_u64().unwrap();
    let result = call(
        &session,
        "platforms.kinetics",
        json!({ "sample": sample, "population": late, "parameter": 2, "bins": 10 }),
    );
    let events = result["events"].as_u64().unwrap();
    assert!((24_000..=26_000).contains(&events), "{events}");
    // Gates count on a 256-step grid, so the edge lands near 500 units.
    close("span start", &result["span"][0], 50.0, 0.5);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn bad_settings_are_refused() {
    let (session, dir, sample) = workspace("refused");
    let ask = |command: &str, extra: Value| {
        let mut arguments = json!({ "sample": sample, "parameter": 1 });
        for (key, value) in extra.as_object().unwrap() {
            arguments[key] = value.clone();
        }
        refused(&session, command, arguments)
    };
    assert_eq!(ask("platforms.proliferation", json!({ "bins": 0 })), "invalid");
    assert_eq!(
        ask("platforms.proliferation", json!({ "min": 100.0, "max": 10.0 })),
        "invalid"
    );
    assert_eq!(ask("platforms.proliferation", json!({ "peaks": 99 })), "invalid");
    assert_eq!(ask("platforms.proliferation", json!({ "cv": -1.0 })), "invalid");
    assert_eq!(
        ask("platforms.proliferation", json!({ "parameter": 9 })),
        "invalid"
    );
    assert_eq!(
        ask("platforms.kinetics", json!({ "statistic": "percentile" })),
        "invalid"
    );
    assert_eq!(
        ask(
            "platforms.kinetics",
            json!({ "statistic": "percentile", "percentile": 120.0 })
        ),
        "invalid"
    );
    assert_eq!(
        ask(
            "platforms.kinetics",
            json!({ "statistic": "percent_over_threshold" })
        ),
        "invalid"
    );
    assert_eq!(
        ask("platforms.kinetics", json!({ "threshold_percentile": 95.0 })),
        "invalid"
    );
    assert_eq!(ask("platforms.kinetics", json!({ "bins": 0 })), "invalid");
    let _ = fs::remove_dir_all(dir);
}
