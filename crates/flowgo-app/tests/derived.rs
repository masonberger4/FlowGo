//! Derived parameters through the app's commands: created, listed,
//! plotted, gated, measured, removed and undone.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use flowgo_fcs::FcsFile;
use serde_json::{Value, json};

const SAMPLE: &str = "fortessa_fcs3.0_float_be.fcs";

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../flowgo-fcs/tests/data/public")
        .join(name)
}

fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "flowgo-derived-{name}-{}-{}",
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

/// A workspace with the sample in it, and the sample's id.
fn workspace(name: &str) -> (Session, PathBuf, u64) {
    let dir = scratch(name);
    let session = Session::new(SessionConfig::under(dir.join("app")));
    call(
        &session,
        "workspace.create",
        json!({ "path": dir.join("w.flowgo") }),
    );
    let report = call(&session, "samples.add", json!({ "paths": [fixture(SAMPLE)] }));
    let id = report["added"][0].as_u64().unwrap();
    (session, dir, id)
}

/// Every parameter of the sample, in memory.
fn columns() -> Vec<Vec<f64>> {
    let file = FcsFile::open(fixture(SAMPLE)).unwrap();
    (0..file.parameters().len())
        .map(|index| file.read_column(index).unwrap())
        .collect()
}

fn names(session: &Session, sample: u64) -> Vec<String> {
    call(session, "scales.list", json!({ "sample": sample }))
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["name"].as_str().unwrap().to_owned())
        .collect()
}

fn mean(session: &Session, sample: u64, population: Option<u64>, parameter: usize) -> f64 {
    let request = match population {
        Some(p) => json!({ "population": p, "stat": "mean", "parameter": parameter }),
        None => json!({ "stat": "mean", "parameter": parameter }),
    };
    call(
        session,
        "stats.compute",
        json!({ "sample": sample, "requests": [request] }),
    )["values"][0]
        .as_f64()
        .unwrap()
}

#[test]
fn derived_parameters_are_made_used_and_undone() {
    let (s, dir, id) = workspace("made");
    let data = columns();
    let own = names(&s, id);
    let (a, b) = (own[0].clone(), own[1].clone());

    // A bad formula or name is refused, and nothing is stored.
    assert_eq!(
        code(&s, "derived.put", json!({ "name": "R", "formula": "[A] +" })),
        "invalid"
    );
    assert_eq!(
        code(
            &s,
            "derived.put",
            json!({ "name": " ", "formula": format!("[{a}]") })
        ),
        "invalid"
    );
    assert_eq!(
        code(
            &s,
            "derived.put",
            json!({ "name": "R", "formula": format!("[{a}]"), "min": 5, "max": 1 })
        ),
        "invalid"
    );
    assert_eq!(
        code(&s, "derived.check", json!({ "formula": "[Nope]", "sample": id })),
        "invalid"
    );
    let checked = call(
        &s,
        "derived.check",
        json!({ "formula": format!("[{a}]/[{b}]"), "sample": id }),
    );
    assert_eq!(checked["parameters"], json!([a, b]));
    assert_eq!(call(&s, "derived.list", Value::Null), json!([]));

    let made = call(
        &s,
        "derived.put",
        json!({ "name": "Ratio", "formula": format!("[{a}] / [{b}]"), "max": 10 }),
    );
    assert_eq!(made["label"], "Create derived parameter Ratio");
    let list = call(&s, "derived.list", Value::Null);
    assert_eq!(list[0]["name"], "Ratio");
    assert_eq!(list[0]["samples"], 1);
    let derived_id = list[0]["id"].as_u64().unwrap();

    // The sample now has it, last, on the linear axis it was given.
    let rows = call(&s, "scales.list", json!({ "sample": id }));
    let row = rows.as_array().unwrap().last().unwrap().clone();
    assert_eq!(row["name"], "Ratio");
    assert_eq!(row["scale"], json!({ "type": "linear", "min": 0.0, "max": 10.0 }));
    let ratio = row["index"].as_u64().unwrap() as usize;
    assert_eq!(ratio, own.len());

    // Its values are the formula's, in 32-bit floats, with 0 where the
    // formula has no finite value.
    let expected: Vec<f64> = data[0]
        .iter()
        .zip(&data[1])
        .map(|(x, y)| {
            let v = x / y;
            if v.is_finite() { f64::from(v as f32) } else { 0.0 }
        })
        .collect();
    let want = expected.iter().sum::<f64>() / expected.len() as f64;
    let got = mean(&s, id, None, ratio);
    assert!(
        (got - want).abs() <= want.abs() * 1e-9 + 1e-12,
        "mean {got} against {want}"
    );

    // A derived parameter of a derived parameter.
    call(
        &s,
        "derived.put",
        json!({ "name": "Double", "formula": "2 * [Ratio]" }),
    );
    let twice = names(&s, id).iter().position(|n| n == "Double").unwrap();
    assert!((mean(&s, id, None, twice) - 2.0 * got).abs() <= got.abs() * 1e-9);

    // It can be plotted and gated like any parameter.
    let mut sorted = expected.clone();
    sorted.sort_by(f64::total_cmp);
    let median = sorted[sorted.len() / 2];
    let (hi_x, y_hi) = (
        sorted[sorted.len() - 1] * 2.0 + 1.0,
        data[1].iter().cloned().fold(0.0, f64::max) * 2.0 + 1.0,
    );
    let gate = json!({ "type": "polygon", "x": ratio, "y": 1,
        "vertices": [[median, -1.0], [hi_x, -1.0], [hi_x, y_hi], [median, y_hi]] });
    let added = call(
        &s,
        "gates.add",
        json!({ "sample": id, "name": "High ratio", "gate": gate }),
    );
    let high = added["ids"][0].as_u64().unwrap();
    let tree = call(&s, "gates.tree", json!({ "sample": id }));
    let count = tree["populations"][0]["count"].as_u64().unwrap();
    assert!(count > 0 && count < data[0].len() as u64, "{count}");
    assert!(mean(&s, id, Some(high), ratio) >= median * 0.99);
    let (_, counts) = frame(&s, json!({ "sample": id, "x": ratio, "y": 1, "bins": 64 }));
    assert!(counts.iter().any(|c| *c > 0));

    // Changing the formula changes the values; undo brings them back.
    call(
        &s,
        "derived.put",
        json!({ "id": derived_id, "name": "Ratio", "formula": format!("[{b}] / [{a}]") }),
    );
    assert!((mean(&s, id, None, ratio) - got).abs() > 1e-9);
    call(&s, "history.undo", Value::Null);
    assert!((mean(&s, id, None, ratio) - got).abs() <= got.abs() * 1e-9);

    // Removing it leaves the gate without a count; undo restores both.
    let removed = call(&s, "derived.remove", json!({ "id": derived_id }));
    assert_eq!(removed["label"], "Remove derived parameter Ratio");
    assert!(!names(&s, id).contains(&"Ratio".to_owned()));
    assert!(!names(&s, id).contains(&"Double".to_owned()));
    let gone = call(&s, "gates.tree", json!({ "sample": id }));
    assert_eq!(gone["populations"][0]["count"], Value::Null);
    call(&s, "history.undo", Value::Null);
    let back = call(&s, "gates.tree", json!({ "sample": id }));
    assert_eq!(back["populations"][0]["count"].as_u64(), Some(count));

    // Everything is in the file: a new session finds it there.
    call(&s, "workspace.close", Value::Null);
    let again = Session::new(SessionConfig::under(dir.join("app")));
    call(&again, "workspace.open", json!({ "path": dir.join("w.flowgo") }));
    assert_eq!(
        call(&again, "derived.list", Value::Null)
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let tree = call(&again, "gates.tree", json!({ "sample": id }));
    assert_eq!(tree["populations"][0]["count"].as_u64(), Some(count));
    let _ = fs::remove_dir_all(&dir);
}
