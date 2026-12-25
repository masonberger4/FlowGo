//! The table editor through the app's commands, on the public FCS file:
//! tables made, changed, undone, previewed over a group and exported.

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
        "flowgo-tables-{name}-{}-{}",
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

/// The public file again under another name, one bit of its last value
/// flipped so that it is another data set.
fn variant(dir: &Path, name: &str, bit: u8) -> PathBuf {
    let mut bytes = fs::read(fixture()).unwrap();
    let data_end: usize = std::str::from_utf8(&bytes[34..42])
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    bytes[data_end] ^= bit;
    let path = dir.join(name);
    fs::write(&path, bytes).unwrap();
    path
}

#[test]
fn a_table_is_edited_previewed_and_exported() {
    let dir = scratch("run");
    let s = Session::new(SessionConfig::under(dir.join("app")));
    call(&s, "workspace.create", json!({ "path": dir.join("w.flowgo") }));
    let added = call(
        &s,
        "samples.add",
        json!({ "paths": [variant(&dir, "one.fcs", 1), variant(&dir, "two.fcs", 2)] }),
    );
    let ids: Vec<u64> = added["added"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect();
    let (first, second) = (ids[0], ids[1]);

    // The first sample gets the gate Half; the second has none.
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
    let parameter = call(&s, "scales.list", json!({ "sample": first }))[1]["name"]
        .as_str()
        .unwrap()
        .to_owned();

    // A new table is named for its number, and its creation is undone.
    let made = call(&s, "tables.create", json!({}));
    let id = made["ids"][0].as_u64().unwrap();
    assert_eq!(made["tables"][0]["name"], "Table 1");
    call(&s, "history.undo", json!({}));
    assert_eq!(call(&s, "tables.list", json!({})), json!([]));
    call(&s, "history.redo", json!({}));

    let table = json!({
        "name": "Results",
        "columns": [
            { "kind": "statistic", "path": ["Half"], "stat": "count" },
            { "kind": "statistic", "path": ["Half"], "stat": "freq_parent" },
            { "kind": "statistic", "path": ["Half"], "stat": "median", "parameter": parameter },
            { "kind": "keyword", "name": "$fil", "rename": "File" },
            { "kind": "statistic", "path": [], "stat": "count", "hidden": true },
        ]
    });
    let changed = call(
        &s,
        "tables.update",
        json!({ "id": id, "table": table, "label": "Add columns" }),
    );
    assert_eq!(changed["label"], "Add columns");
    let headers = &changed["tables"][0]["headers"];
    assert_eq!(headers[0], "Half | Count");
    assert_eq!(headers[1], "Half | Freq. of Parent");
    assert_eq!(headers[2], format!("Half | Median ({parameter})"));
    assert_eq!(headers[3], "File");

    // Statistics that cannot be computed are refused.
    let bad = json!({ "name": "Bad", "columns": [{ "kind": "statistic", "stat": "median" }] });
    assert_eq!(
        code(&s, "tables.update", json!({ "id": id, "table": bad })),
        "invalid"
    );

    let expected = call(
        &s,
        "stats.compute",
        json!({ "sample": first, "requests": [{ "population": half, "stat": "count" }] }),
    )["values"][0]
        .as_f64()
        .unwrap();
    let preview = call(&s, "tables.preview", json!({ "id": id }));
    assert_eq!(preview["samples"], 2);
    assert_eq!(
        preview["headers"].as_array().unwrap().len(),
        4,
        "hidden column left out"
    );
    let rows = preview["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 4, "two samples, then Mean and SD");
    assert_eq!(rows[0]["sample"], first);
    assert_eq!(rows[0]["label"], "one.fcs");
    let count: f64 = rows[0]["cells"][0]
        .as_str()
        .unwrap()
        .replace(',', "")
        .parse()
        .unwrap();
    assert!((count - expected).abs() < 0.5, "{count} against {expected}");
    assert!(rows[0]["cells"][1].as_str().unwrap().ends_with('%'));
    assert!(
        !rows[0]["cells"][3].as_str().unwrap().is_empty(),
        "keyword read from the file"
    );
    // The second sample has no Half: its statistics are empty, with the reason.
    assert_eq!(rows[1]["sample"], second);
    assert_eq!(rows[1]["cells"][0], "");
    assert!(!rows[1]["cells"][3].as_str().unwrap().is_empty());
    assert_eq!(rows[2]["label"], "Mean");
    assert!(
        preview["problems"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p == "two.fcs has no population Half."),
        "{preview}"
    );

    // Over a group of the first sample alone.
    let group = call(&s, "groups.create", json!({ "name": "Only one", "live": false }))["ids"][0]
        .as_u64()
        .unwrap();
    call(
        &s,
        "groups.add_samples",
        json!({ "group": group, "samples": [first] }),
    );
    let one = call(
        &s,
        "tables.preview",
        json!({ "id": id, "group": group, "summary_rows": false }),
    );
    assert_eq!(one["rows"].as_array().unwrap().len(), 1);

    // Exported to CSV and to Excel.
    let csv = dir.join("out.csv");
    let report = call(&s, "tables.export", json!({ "id": id, "path": csv }));
    assert_eq!(report["rows"], 2);
    assert_eq!(report["columns"], 4);
    let text = fs::read_to_string(&csv).unwrap();
    assert!(
        text.starts_with(",Half | Count,Half | Freq. of Parent,"),
        "{text}"
    );
    assert!(text.contains("\r\nMean,"));
    let xlsx = dir.join("out.xlsx");
    call(&s, "tables.export", json!({ "id": id, "path": xlsx }));
    assert_eq!(&fs::read(&xlsx).unwrap()[..2], b"PK");
    assert_eq!(
        code(
            &s,
            "tables.export",
            json!({ "id": id, "path": dir.join("out.xls") })
        ),
        "invalid"
    );

    // Removing is a step of undo too.
    call(&s, "tables.remove", json!({ "id": id }));
    assert_eq!(call(&s, "tables.list", json!({})), json!([]));
    call(&s, "history.undo", json!({}));
    assert_eq!(call(&s, "tables.list", json!({}))[0]["name"], "Results");
}

#[test]
fn a_table_is_exported_long_for_tableau() {
    let dir = scratch("tableau");
    let s = Session::new(SessionConfig::under(dir.join("app")));
    call(&s, "workspace.create", json!({ "path": dir.join("w.flowgo") }));
    call(
        &s,
        "samples.add",
        json!({ "paths": [variant(&dir, "A01-one.fcs", 1), variant(&dir, "B12-two.fcs", 2)] }),
    );
    let id = call(&s, "tables.create", json!({}))["ids"][0].as_u64().unwrap();
    let table = json!({
        "name": "Results",
        "columns": [
            { "kind": "statistic", "path": [], "stat": "count" },
            { "kind": "keyword", "name": "$fil", "rename": "File" },
            { "kind": "statistic", "path": ["Missing"], "stat": "count" },
            { "kind": "formula", "formula": "<Cell column=\"Count\"/>*2", "rename": "Twice" },
        ]
    });
    call(&s, "tables.update", json!({ "id": id, "table": table }));

    let csv = dir.join("tableau.csv");
    let report = call(
        &s,
        "tables.export",
        json!({ "id": id, "path": csv, "layout": "tableau" }),
    );
    // Two samples, three statistic and formula columns each.
    assert_eq!(report["rows"], 6);
    let text = fs::read_to_string(&csv).unwrap();
    let lines: Vec<&str> = text.split("\r\n").filter(|l| !l.is_empty()).collect();
    assert_eq!(
        lines[0],
        "Sample,Well,Plate Row,Plate Column,File,Population,Population Path,Statistic,Parameter,Measure,Value,Text Value,Off scale %,Off scale limit"
    );
    assert_eq!(lines.len(), 7, "{text}");
    assert!(lines[1].starts_with("A01-one.fcs,A01,A,1,"), "{text}");
    assert!(lines[1].contains(",All events,,Count,,Count,"), "{}", lines[1]);
    // The well comes from the file's own well keyword before its name.
    assert!(lines[4].starts_with("B12-two.fcs,A01,A,1,"), "{text}");
    assert!(!text.contains("Mean"));
    // The formula is computed: twice the count.
    let count: f64 = lines[1].split(',').nth(10).unwrap().parse().unwrap();
    let twice: f64 = lines[3].split(',').nth(10).unwrap().parse().unwrap();
    assert_eq!(twice, count * 2.0, "{text}");

    let xlsx = dir.join("tableau.xlsx");
    call(
        &s,
        "tables.export",
        json!({ "id": id, "path": xlsx, "layout": "tableau" }),
    );
    assert_eq!(&fs::read(&xlsx).unwrap()[..2], b"PK");
    assert_eq!(
        code(
            &s,
            "tables.export",
            json!({ "id": id, "path": csv, "layout": "wide" })
        ),
        "invalid"
    );
}
