//! Plate heat maps through the interface's command, on the public FCS file.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use serde_json::{Value, json};

const SAMPLE: &str = "fortessa_fcs3.0_float_be.fcs";

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../flowgo-fcs/tests/data/public")
        .join(SAMPLE)
}

fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "flowgo-plate-{name}-{}-{}",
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

/// The public file again under another name, one bit of its last value
/// flipped so that it is another data set. The file's own well, A01, is
/// rewritten to `well`, or its keyword is taken away.
fn variant(dir: &Path, name: &str, bit: u8, well: Option<&str>) -> PathBuf {
    let mut bytes = fs::read(fixture()).unwrap();
    let data_end: usize = std::str::from_utf8(&bytes[34..42])
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    bytes[data_end] ^= bit;
    let at = bytes.windows(7).position(|w| w == b"WELL ID").unwrap();
    match well {
        Some(well) => {
            assert_eq!(&bytes[at + 8..at + 11], b"A01");
            bytes[at + 8..at + 11].copy_from_slice(well.as_bytes());
        }
        None => bytes[at..at + 7].copy_from_slice(b"WELL XX"),
    }
    let path = dir.join(name);
    fs::write(&path, bytes).unwrap();
    path
}

#[test]
fn a_heat_map_places_each_sample_and_matches_the_statistics_panel() {
    let dir = scratch("map");
    let s = Session::new(SessionConfig::under(dir.join("app")));
    call(&s, "workspace.create", json!({ "path": dir.join("w.flowgo") }));
    let added = call(
        &s,
        "samples.add",
        json!({ "paths": [
            variant(&dir, "first.fcs", 1, Some("B03")),
            variant(&dir, "h12.fcs", 2, None),
            variant(&dir, "Blank.fcs", 4, None),
        ] }),
    );
    let ids: Vec<u64> = added["added"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect();
    let (first, second, blank) = (ids[0], ids[1], ids[2]);

    // The first sample's well is its keyword, the second's is its file
    // name, and the third has none.
    // The first two samples get the gate Half and, inside it, Inner; the
    // third gets none.
    let median = call(
        &s,
        "stats.compute",
        json!({ "sample": first, "requests": [{ "stat": "median", "parameter": 0 }] }),
    )["values"][0]
        .as_f64()
        .unwrap();
    let half = call(
        &s,
        "gates.add",
        json!({ "sample": first, "name": "Half",
                "gate": { "type": "range", "x": 0, "range": { "min": median } } }),
    )["ids"][0]
        .as_u64()
        .unwrap();
    let inner = call(
        &s,
        "gates.add",
        json!({ "sample": first, "name": "Inner", "parent": half,
                "gate": { "type": "range", "x": 1, "range": { "min": 0.0 } } }),
    )["ids"][0]
        .as_u64()
        .unwrap();
    call(&s, "gates.copy", json!({ "from": first, "to": [second] }));

    let name = call(&s, "scales.list", json!({ "sample": first }))[1]["name"]
        .as_str()
        .unwrap()
        .to_owned();
    let map = call(
        &s,
        "plate.heatmap",
        json!({ "samples": ids, "path": ["Half", "Inner"], "stat": "median", "parameter": name }),
    );
    let cells = map["cells"].as_array().unwrap();
    assert_eq!(cells.len(), 3);
    assert_eq!(
        (&cells[0]["well"], &cells[0]["row"], &cells[0]["column"]),
        (&json!("B03"), &json!(1), &json!(2))
    );
    assert_eq!(
        (&cells[1]["well"], &cells[1]["row"], &cells[1]["column"]),
        (&json!("h12"), &json!(7), &json!(11))
    );
    assert!(cells[2].get("well").is_none());

    let direct = call(
        &s,
        "stats.compute",
        json!({ "sample": first, "requests": [{ "population": inner, "stat": "median", "parameter": 1 }] }),
    )["values"][0]
        .as_f64()
        .unwrap();
    assert_eq!(cells[0]["value"].as_f64().unwrap(), direct);
    assert!(cells[1]["value"].is_number());
    assert!(cells[0].get("problem").is_none());

    // A sample without the population keeps its cell and says why.
    assert!(cells[2]["value"].is_null());
    assert_eq!(
        cells[2]["problem"],
        "Blank.fcs has no population named Half / Inner."
    );
    let (low, high) = (map["low"].as_f64().unwrap(), map["high"].as_f64().unwrap());
    assert!(low <= direct && direct <= high);

    // All events, counted: every sample has a value.
    let counts = call(
        &s,
        "plate.heatmap",
        json!({ "samples": [blank], "stat": "count" }),
    );
    assert!(counts["cells"][0]["value"].as_f64().unwrap() > 0.0);
    assert_eq!(counts["low"], counts["high"]);

    // A parameter one sample lacks is that sample's problem alone.
    let lacking = call(
        &s,
        "plate.heatmap",
        json!({ "samples": [first], "stat": "mean", "parameter": "No such" }),
    );
    assert_eq!(
        lacking["cells"][0]["problem"],
        "first.fcs has no parameter named No such."
    );
    assert!(lacking["low"].is_null());

    // A statistic that makes no sense is an error for the whole map.
    for arguments in [
        json!({ "samples": ids, "stat": "nonsense" }),
        json!({ "samples": ids, "stat": "median" }),
        json!({ "samples": ids, "stat": "freq_of" }),
        json!({ "samples": [999_999], "stat": "count" }),
    ] {
        assert!(dispatch(&s, "plate.heatmap", arguments).is_err());
    }
}
