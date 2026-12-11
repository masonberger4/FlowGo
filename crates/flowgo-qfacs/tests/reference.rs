//! The port must give what the Python qFACS gives (github.com/masonberger4/qfacs, main).
//!
//! Each case is a JSON file of `{setup, data, expected}`: the setup and measurements in this
//! crate's form, and the Python analysis's results on the same inputs (written by a script run
//! against the Python package). `tests/data/synthetic.json` is a made-up plate with generic names.
//! Private cases (real data) are read from the folder in `FLOWGO_QFACS_CASES` when it is set:
//! `FLOWGO_QFACS_CASES=<folder> cargo test -p flowgo-qfacs --test reference -- --nocapture`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, missing_docs)]

use std::path::Path;

use flowgo_qfacs::{Level, Measurements, Model, Setup, analyze};
use serde_json::Value;

fn close(got: Option<f64>, want: &Value, what: &str) {
    match (got, want.as_f64()) {
        (None, None) => {}
        (Some(g), Some(w)) => {
            let tol = 1e-6 * w.abs().max(1e-6);
            assert!((g - w).abs() <= tol, "{what}: got {g}, Python {w}");
        }
        (g, _) => panic!("{what}: got {g:?}, Python {want}"),
    }
}

fn check(path: &Path) -> usize {
    let case: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let setup: Setup = serde_json::from_value(case["setup"].clone()).unwrap();
    let data: Measurements = serde_json::from_value(case["data"].clone()).unwrap();
    let exp = &case["expected"];
    let res = analyze(&setup, &data);
    let errors: Vec<_> = res.issues.iter().filter(|i| i.level == Level::Error).collect();
    assert!(errors.is_empty(), "{}: {errors:?}", path.display());

    for (run, b) in exp["beads"].as_object().unwrap() {
        let c = res.bead(run).unwrap();
        close(Some(c.slope), &b["slope"], "bead slope");
        close(Some(c.intercept), &b["intercept"], "bead intercept");
        close(Some(c.r2), &b["r2"], "bead R²");
        assert_eq!(c.qc, b["qc"].as_str().unwrap());
    }
    let wells = exp["wells"].as_array().unwrap();
    assert_eq!(res.wells.len(), wells.len());
    for (w, e) in res.wells.iter().zip(wells) {
        let id = format!("{} {}", w.well.plate_id, w.well.well);
        assert_eq!(
            id,
            format!("{} {}", e["plate"].as_str().unwrap(), e["well"].as_str().unwrap())
        );
        close(w.pe, &e["pe"], &format!("{id} PE"));
        close(w.abc, &e["abc"], &format!("{id} ABC"));
        close(w.specific, &e["specific"], &format!("{id} specific"));
        let flags: Vec<&str> = e["flags"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f.as_str().unwrap())
            .collect();
        assert_eq!(w.flags, flags, "{id} flags");
    }
    let fits = exp["fits"].as_array().unwrap();
    assert_eq!(res.fits.len(), fits.len());
    for e in fits {
        let model = if e["model"] == "NS" {
            Model::Ns
        } else {
            Model::Isotype
        };
        let (line, ab) = (e["cell_line"].as_str().unwrap(), e["reagent"].as_str().unwrap());
        let f = res
            .fit(line, ab, model)
            .unwrap_or_else(|| panic!("no fit {line} {ab} {model:?}"));
        let id = format!("{line} {ab} {model:?}");
        assert_eq!(f.status(), e["status"].as_str().unwrap(), "{id} status");
        assert_eq!(f.fit.n as u64, e["n"].as_u64().unwrap(), "{id} n");
        close(f.antigens, &e["antigens"], &format!("{id} antigens"));
        close(f.fit.bmax, &e["bmax"], &format!("{id} Bmax"));
        close(f.fit.kd, &e["kd"], &format!("{id} Kd"));
        close(f.fit.ns, &e["ns"], &format!("{id} NS"));
        close(f.fit.r2, &e["r2"], &format!("{id} R²"));
        close(f.kd_nm, &e["kd_nm"], &format!("{id} Kd nM"));
        close(
            f.fit.bmax_ci.map(|c| c.0),
            &e["bmax_ci"][0],
            &format!("{id} Bmax CI low"),
        );
        close(
            f.fit.bmax_ci.map(|c| c.1),
            &e["bmax_ci"][1],
            &format!("{id} Bmax CI high"),
        );
        close(
            f.fit.kd_ci.map(|c| c.0),
            &e["kd_ci"][0],
            &format!("{id} Kd CI low"),
        );
        close(
            f.fit.kd_ci.map(|c| c.1),
            &e["kd_ci"][1],
            &format!("{id} Kd CI high"),
        );
        let flags: Vec<&str> = e["flags"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f.as_str().unwrap())
            .collect();
        assert_eq!(f.flags, flags, "{id} flags");
    }
    fits.len()
}

#[test]
fn synthetic_plate_matches_python() {
    let n = check(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/synthetic.json"));
    assert_eq!(n, 11);
}

#[test]
fn private_cases_match_python() {
    let Ok(dir) = std::env::var("FLOWGO_QFACS_CASES") else {
        return;
    };
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no .json case in {dir}");
    for f in files {
        let n = check(&f);
        println!("{}: {n} fits match", f.file_name().unwrap().to_string_lossy());
    }
}
