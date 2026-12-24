//! The LEGENDplex commands on a made-up plate: bead files whose reporter follows a known
//! standard curve, so the analysis must find the concentrations the files were made with,
//! both from FlowGo's own bead identification and from FlowGo gates.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};

use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use serde_json::{Value, json};

fn scratch() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("flowgo-legendplex-app-{}", std::process::id()));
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

/// A small repeatable generator: uniform in (0, 1), and normal.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }
    fn normal(&mut self) -> f64 {
        (-2.0 * self.next().ln()).sqrt() * (std::f64::consts::TAU * self.next()).cos()
    }
}

/// The kit: (name, set, bead ID, scatter centre log10 FSC, log10 SSC, log10 classification, EC50).
const BEADS: [(&str, &str, u32, f64, f64, f64, f64); 3] = [
    ("IL-6", "A", 4, 4.3, 3.7, 2.5, 800.0),
    ("TNF", "A", 5, 4.3, 3.7, 3.6, 2500.0),
    ("IFN-g", "B", 3, 4.7, 4.2, 3.0, 1500.0),
];
const TOP: f64 = 10_000.0;

/// Reporter MFI at a concentration: a 4PL curve.
fn mfi(conc: f64, ec50: f64) -> f64 {
    let (a, d, b) = (30.0, 40_000.0, 1.3);
    d + (a - d) / (1.0 + (conc / ec50).powf(b))
}

/// Writes an FCS 3.1 file of FSC-A, SSC-A, APC-A and PE-A (32-bit floats) for a well whose
/// analytes are at `conc` (one per bead, in BEADS order).
fn write_well(path: &Path, well: &str, conc: [f64; 3], seed: u64) {
    let mut rng = Rng(seed * 2_654_435_761 + 1);
    let mut data: Vec<f32> = Vec::new();
    for (k, bead) in BEADS.iter().enumerate() {
        for _ in 0..300 {
            let jitter = |rng: &mut Rng, sd: f64| 10f64.powf(sd * rng.normal());
            data.push((10f64.powf(bead.3) * jitter(&mut rng, 0.03)) as f32);
            data.push((10f64.powf(bead.4) * jitter(&mut rng, 0.03)) as f32);
            data.push((10f64.powf(bead.5) * jitter(&mut rng, 0.04)) as f32);
            data.push((mfi(conc[k], bead.6) * jitter(&mut rng, 0.02)) as f32);
        }
    }
    let pairs = [
        ("$BEGINANALYSIS", "0".to_owned()),
        ("$ENDANALYSIS", "0".to_owned()),
        ("$BEGINSTEXT", "0".to_owned()),
        ("$ENDSTEXT", "0".to_owned()),
        ("$BEGINDATA", "4096".to_owned()),
        ("$ENDDATA", (4096 + data.len() * 4 - 1).to_string()),
        ("$BYTEORD", "1,2,3,4".to_owned()),
        ("$DATATYPE", "F".to_owned()),
        ("$MODE", "L".to_owned()),
        ("$NEXTDATA", "0".to_owned()),
        ("$PAR", "4".to_owned()),
        ("$TOT", (data.len() / 4).to_string()),
        ("$WELLID", well.to_owned()),
        ("$P1N", "FSC-A".to_owned()),
        ("$P2N", "SSC-A".to_owned()),
        ("$P3N", "APC-A".to_owned()),
        ("$P4N", "PE-A".to_owned()),
    ];
    let mut text = String::from("|");
    for (k, v) in &pairs {
        text.push_str(&format!("{k}|{v}|"));
    }
    for p in 1..=4 {
        text.push_str(&format!("$P{p}B|32|$P{p}E|0,0|$P{p}R|262144|"));
    }
    let mut file = vec![b' '; 4096];
    let head = format!(
        "FCS3.1    {:>8}{:>8}{:>8}{:>8}{:>8}{:>8}",
        256,
        256 + text.len() - 1,
        4096,
        4096 + data.len() * 4 - 1,
        0,
        0
    );
    file[..head.len()].copy_from_slice(head.as_bytes());
    file[256..256 + text.len()].copy_from_slice(text.as_bytes());
    for v in data {
        file.extend_from_slice(&v.to_le_bytes());
    }
    fs::write(path, file).unwrap();
}

/// Standards C7 to C0 in A1 to A8 and B1 to B8; samples in C1 to C3 at a dilution of 2.
const SAMPLES: [(&str, [f64; 3]); 3] = [
    ("C1", [500.0, 2000.0, 100.0]),
    ("C2", [3000.0, 400.0, 1200.0]),
    ("C3", [150.0, 6000.0, 4000.0]),
];

fn plate(dir: &Path) -> Vec<String> {
    let mut paths = Vec::new();
    let mut seed = 1;
    for row in ["A", "B"] {
        for col in 1..=8 {
            let level = 8 - col;
            let conc = if level == 0 {
                0.0
            } else {
                TOP / 4f64.powi(7 - level)
            };
            let well = format!("{row}{col}");
            let path = dir.join(format!("{row}{col:02}-Std.fcs"));
            write_well(&path, &well, [conc; 3], seed);
            seed += 1;
            paths.push(path.to_string_lossy().into_owned());
        }
    }
    for (well, conc) in SAMPLES {
        let path = dir.join(format!("{well}-Sample.fcs"));
        write_well(&path, well, conc.map(|c| c / 2.0), seed);
        seed += 1;
        paths.push(path.to_string_lossy().into_owned());
    }
    paths
}

fn setup() -> Value {
    let mut standards = Vec::new();
    for row in ["A", "B"] {
        for col in 1..=8 {
            standards.push(json!({ "well": format!("{row}{col}"), "level": 8 - col }));
        }
    }
    json!({
        "analytes": BEADS.iter().map(|b| json!({
            "name": b.0, "set": b.1, "bead_id": b.2, "top_concentration": TOP, "units": "pg/mL"
        })).collect::<Vec<_>>(),
        "standards": standards,
        "samples": SAMPLES.iter().map(|(w, _)| json!({ "well": w, "sample": format!("S {w}"), "dilution": 2.0 })).collect::<Vec<_>>(),
    })
}

fn check(run: &Value) {
    for (well, conc) in SAMPLES {
        for (k, bead) in BEADS.iter().enumerate() {
            let row = run["results"]["wells"]
                .as_array()
                .unwrap()
                .iter()
                .find(|w| w["well"] == well && w["analyte"] == bead.0)
                .unwrap_or_else(|| panic!("no result for {well} {}", bead.0));
            let got = row["final_concentration"].as_f64().unwrap();
            assert!(
                (got / conc[k] - 1.0).abs() < 0.1,
                "{well} {}: {got} against {}",
                bead.0,
                conc[k]
            );
        }
    }
}

#[test]
fn finds_the_concentrations_the_plate_was_made_with() {
    let dir = scratch();
    let paths = plate(&dir);
    let s = Session::new(SessionConfig::under(dir.join("app")));
    call(&s, "workspace.create", json!({ "path": dir.join("lp.flowgo") }));
    call(&s, "samples.add", json!({ "paths": paths }));

    let empty = call(&s, "legendplex.get", json!({}));
    assert_eq!(empty["stored"], false);
    assert_eq!(empty["config"]["source"], "auto");

    let config = json!({ "setup": setup() });
    let view = call(
        &s,
        "legendplex.set",
        json!({ "config": config, "label": "Set up LEGENDplex" }),
    );
    assert_eq!(view["done"], true);
    assert!(
        view["parameters"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p == "APC-A")
    );

    // Automatic bead identification.
    let run = call(&s, "legendplex.run", json!({}));
    assert!(
        run["problems"].as_array().unwrap().is_empty(),
        "{}",
        run["problems"]
    );
    assert_eq!(run["gates"].as_object().unwrap().len(), 19);
    check(&run);

    // The math of a run's numbers, down to the medians of its beads.
    let same = |math: &Value, value: &Value| {
        let result: f64 = math["result"].as_str().unwrap().parse().unwrap();
        assert_eq!(Some(result), value.as_f64(), "{math}");
    };
    let of_well = |well: &Value, number: &str| {
        json!({ "of": "well", "analyte": well["analyte"], "well": well["well"],
            "sample": well["sample"], "number": number })
    };
    for well in run["results"]["wells"].as_array().unwrap() {
        let math = call(&s, "math.legendplex", of_well(well, "mfi"));
        same(&math, &well["mfi"]);
        assert_eq!(math["steps"].as_array().unwrap().len(), 1, "{math}");
        assert_eq!(math["tables"][0]["rows"].as_array().unwrap().len(), 3);
        assert!(math["notes"].as_array().unwrap().is_empty(), "{math}");
    }
    let sample = &run["results"]["samples"][0];
    let of_sample = json!({ "of": "sample", "analyte": sample["analyte"], "sample": sample["sample"] });
    same(&call(&s, "math.legendplex", of_sample.clone()), &sample["mean"]);

    // Gating review: a well's events and gates; one well's gates stamped to every well.
    let first = &run["samples"][0];
    let well = first["well"].as_str().unwrap().to_owned();
    let events = call(
        &s,
        "legendplex.events",
        json!({ "sample": first["sample"], "well": well }),
    );
    assert_eq!(events["edited"], false);
    assert!(!events["fsc"].as_array().unwrap().is_empty());
    let gates = events["gates"].clone();
    let stamped: serde_json::Map<String, Value> = run["gates"]
        .as_object()
        .unwrap()
        .keys()
        .map(|w| (w.clone(), gates.clone()))
        .collect();
    let edited = json!({ "setup": setup(), "edited_gates": stamped, "reviewed": [well] });
    call(
        &s,
        "legendplex.set",
        json!({ "config": edited, "label": "Stamp" }),
    );
    assert_eq!(
        call(
            &s,
            "legendplex.events",
            json!({ "sample": first["sample"], "well": well })
        )["edited"],
        true
    );
    // The math stays that of the run, and says that the workspace has moved on.
    let after = call(&s, "math.legendplex", of_sample.clone());
    same(&after, &sample["mean"]);
    assert!(after["notes"][0].as_str().unwrap().contains("has changed since"));
    let stamped = call(&s, "legendplex.run", json!({}));
    check(&stamped);
    let of = &stamped["results"]["wells"][0];
    let math = call(&s, "math.legendplex", of_well(of, "mfi"));
    same(&math, &of["mfi"]);
    assert!(math["tables"].to_string().contains("edited by hand"));
    let files = call(&s, "legendplex.files", json!({}));
    assert_eq!(files.as_array().unwrap().len(), 19);
    call(
        &s,
        "legendplex.set",
        json!({ "config": config, "label": "Automatic" }),
    );

    // The same with a FlowGo gate per analyte, on one sample's gates copied to all.
    let samples = call(&s, "samples.list", json!({}));
    let ids: Vec<u64> = samples
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_u64().unwrap())
        .collect();
    let first = ids[0];
    let gate = |name: &str, x0: f64, x1: f64, y0: f64, y1: f64| {
        call(
            &s,
            "gates.add",
            json!({ "sample": first, "name": name, "gate": { "type": "rectangle", "x": 0, "y": 2,
                "x_range": { "min": x0, "max": x1 }, "y_range": { "min": y0, "max": y1 } } }),
        );
    };
    let p = |e: f64| 10f64.powf(e);
    gate("IL-6", p(4.15), p(4.45), p(2.3), p(3.0));
    gate("TNF", p(4.15), p(4.45), p(3.3), p(3.9));
    gate("IFN-g", p(4.55), p(4.85), p(2.7), p(3.3));
    call(&s, "gates.copy", json!({ "from": first, "to": &ids[1..] }));
    let mut config = json!({ "setup": setup(), "source": "gates" });
    config["gates"] = json!({ "IL-6": "IL-6", "TNF": "TNF", "IFN-g": "IFN-g" });
    call(&s, "legendplex.set", json!({ "config": config }));
    let run = call(&s, "legendplex.run", json!({}));
    assert!(
        run["problems"].as_array().unwrap().is_empty(),
        "{}",
        run["problems"]
    );
    check(&run);

    // The median is then the gate's own statistic.
    let of = &run["results"]["wells"][0];
    let math = call(&s, "math.legendplex", of_well(of, "mfi"));
    same(&math, &of["mfi"]);
    assert!(math["title"].as_str().unwrap().starts_with("Median of PE-A"));

    // Undo brings back the automatic setup.
    call(&s, "history.undo", json!({}));
    assert_eq!(call(&s, "legendplex.get", json!({}))["config"]["source"], "auto");

    let out = dir.join("results");
    let export = call(&s, "legendplex.export", json!({ "path": out }));
    assert_eq!(export["analytes"], 3);
    assert!(dir.join("results.xlsx").is_file());
    call(&s, "workspace.close", json!({}));
    assert!(dispatch(&s, "math.legendplex", of_sample).is_err());
    let _ = fs::remove_dir_all(&dir);
}
