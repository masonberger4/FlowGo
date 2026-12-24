//! Plate maps through the app's commands, on made-up plates: matched by
//! well, plate and file name, refused when unclear, set in one step of
//! undo, and seen by groups, tables, FlowJo workspaces and the assistant.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use calamine::{Data, Reader, open_workbook_auto};
use flowgo_app::assistant::call_tool;
use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use rust_xlsxwriter::{Format, Workbook};
use serde_json::{Value, json};

/// Writes a small FCS 3.1 file whose events differ by `seed`.
fn write_fcs(path: &Path, plate: &str, well: &str, seed: u32) {
    const EVENTS: usize = 20;
    let text = |start: usize| {
        format!(
            "|$BEGINANALYSIS|0|$ENDANALYSIS|0|$BEGINSTEXT|0|$ENDSTEXT|0|$BEGINDATA|{start:08}|$ENDDATA|{:08}|\
             $BYTEORD|1,2,3,4|$DATATYPE|F|$MODE|L|$NEXTDATA|0|$PAR|1|$TOT|{EVENTS}|$CYT|Test cytometer|\
             $PLATEID|{plate}|$WELLID|{well}|$P1B|32|$P1E|0,0|$P1N|FSC-A|$P1R|262144|",
            start + EVENTS * 4 - 1
        )
    };
    let start = 58 + text(0).len();
    let text = text(start);
    let mut bytes = format!(
        "FCS3.1    {:>8}{:>8}{:>8}{:>8}{:>8}{:>8}",
        58,
        58 + text.len() - 1,
        start,
        start + EVENTS * 4 - 1,
        0,
        0
    )
    .into_bytes();
    bytes.extend_from_slice(text.as_bytes());
    for event in 0..EVENTS as u32 {
        bytes.extend_from_slice(&((seed * 1_000 + event) as f32).to_le_bytes());
    }
    fs::write(path, bytes).unwrap();
}

struct Bench {
    session: Session,
    dir: PathBuf,
}

/// A workspace with wells A1 to B3 on each plate: (folder, the file's plate
/// keyword, start of the file's name).
fn bench(name: &str, plates: &[(&str, &str, &str)]) -> Bench {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "flowgo-platemap-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    let mut paths = Vec::new();
    for (folder, plate, start) in plates {
        fs::create_dir_all(dir.join(folder)).unwrap();
        for at in 0..6u32 {
            let well = format!("{}{:02}", if at < 3 { 'A' } else { 'B' }, at % 3 + 1);
            let path = dir.join(folder).join(format!("{start}{well}-Sample.fcs"));
            write_fcs(&path, plate, &well, paths.len() as u32 + 1);
            paths.push(path);
        }
    }
    let bench = Bench {
        session: Session::new(SessionConfig::under(dir.join("app"))),
        dir,
    };
    bench.call("workspace.create", json!({ "path": bench.dir.join("w.flowgo") }));
    let report = bench.call("samples.add", json!({ "paths": paths }));
    assert_eq!(report["added"].as_array().unwrap().len(), paths.len());
    bench
}

impl Bench {
    fn call(&self, command: &str, arguments: Value) -> Value {
        match dispatch(&self.session, command, arguments) {
            Ok(Reply::Json(value)) => value,
            other => panic!("{command} gave {other:?}"),
        }
    }

    fn refused(&self, command: &str, arguments: Value) -> String {
        match dispatch(&self.session, command, arguments) {
            Err(error) => {
                assert!(error.message.ends_with('.'), "not a sentence: {}", error.message);
                error.message
            }
            Ok(reply) => panic!("{command} should fail, gave {reply:?}"),
        }
    }

    fn tool(&self, name: &str, arguments: Value) -> Value {
        let outcome = call_tool(&self.session, "mcp", name, arguments);
        assert!(!outcome.error, "{name}: {}", outcome.text);
        serde_json::from_str(&outcome.text).unwrap()
    }

    /// The labels of every sample, in order; `-` where it has none.
    fn labels(&self, name: &str) -> Vec<String> {
        self.call("samples.list", json!({}))
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["labels"][name].as_str().unwrap_or("-").to_owned())
            .collect()
    }

    fn undo(&self) {
        assert_eq!(self.call("history.undo", json!({}))["done"], true);
    }
}

const ONE: &[(&str, &str, &str)] = &[("one", "Plate_001", "")];

#[test]
fn a_pasted_list_is_one_step_that_groups_and_tables_see() {
    let b = bench("list", ONE);
    let text =
        "Well\tCell line\tStain\tDose (nM)\nA1-A3\tHeLa\t\t10\nB1\tK562\tPE\t0.5\nA1\t\tPE\t\nC9\tx\ty\tz\n";
    let preview = b.call("platemap.read", json!({ "text": text }));
    assert_eq!(preview["problems"], json!([]));
    assert_eq!(preview["shape"], "list");
    assert_eq!(preview["rows"].as_array().unwrap().len(), 4);
    assert_eq!(preview["rows"][0]["values"], json!(["HeLa", "PE", "10"]));
    assert_eq!(
        preview["changes"],
        json!({ "set": 10, "replaced": 0, "cleared": 0, "same": 0 })
    );
    assert_eq!(
        preview["notes"].as_array().unwrap().len(),
        2,
        "{}",
        preview["notes"]
    );
    assert_eq!(b.labels("Stain"), ["-"; 6], "a preview changes nothing");

    let report = b.call("platemap.apply", json!({ "text": text }));
    assert_eq!(
        report["label"],
        "Plate map: Cell line, Stain, Dose (nM) on 4 samples"
    );
    assert_eq!(b.labels("Cell line"), ["HeLa", "HeLa", "HeLa", "K562", "-", "-"]);
    assert_eq!(b.labels("Stain"), ["PE", "-", "-", "PE", "-", "-"]);
    let again = b.call("platemap.apply", json!({ "text": text }));
    assert_eq!(again["done"], false);

    // A keyword in a table, and one group per value.
    let table = b.call(
        "tables.create",
        json!({ "columns": [{ "kind": "keyword", "name": "cell line" }] }),
    );
    let preview = b.call("tables.preview", json!({ "id": table["ids"][0] }));
    assert!(preview["rows"].to_string().contains("K562"));
    b.call("groups.by_keyword", json!({ "keyword": "Cell line" }));
    assert_eq!(b.call("groups.list", json!({})).as_array().unwrap().len(), 2);
    b.undo();
    b.undo();
    b.undo();
    assert_eq!(b.labels("Cell line"), ["-"; 6]);
}

#[test]
fn an_empty_cell_clears_and_a_column_can_be_left_out_or_renamed() {
    let b = bench("clear", ONE);
    b.call(
        "platemap.apply",
        json!({ "text": "Well,Stain,Dose\nA1,PE,1\nA2,PE,2\nA3,PE,3" }),
    );
    let next = json!({
        "text": "Well,stain,Dose,Notes\nA1,,9,a\nA2,APC,2,b",
        "columns": [{ "from": "stain" }, { "from": "Notes", "name": "Remark" }],
    });
    let report = b.call("platemap.apply", next);
    assert_eq!(
        report["changes"],
        json!({ "set": 2, "replaced": 1, "cleared": 1, "same": 0 })
    );
    assert_eq!(b.labels("Stain"), ["-", "-", "PE", "-", "-", "-"]);
    assert_eq!(b.labels("stain"), ["-", "APC", "-", "-", "-", "-"]);
    assert_eq!(b.labels("Dose"), ["1", "2", "3", "-", "-", "-"]);
    assert_eq!(b.labels("Remark"), ["a", "b", "-", "-", "-", "-"]);
}

#[test]
fn what_is_unclear_changes_nothing() {
    let b = bench(
        "unclear",
        &[("one", "Plate_001", "P01_"), ("two", "Plate_001", "P02_")],
    );
    let list = "Well,Stain\nA1,PE";
    let told = b.refused("platemap.apply", json!({ "text": list }));
    assert!(told.starts_with("Well A1 is 2 of the samples."), "{told}");
    let both = b.call("platemap.apply", json!({ "text": list, "every_plate": true }));
    assert_eq!(both["matched"], 2);
    b.undo();
    for (text, start) in [
        (
            "Plate,Well,Stain\n1,A1,PE\n1,A1,APC",
            "Stain of P01_A01-Sample.fcs is both PE and APC.",
        ),
        (
            "Plate,Well,Stain\n7,A1,PE\n8,A1,PE",
            "No sample could be told to be of plate 7, 8.",
        ),
        ("Plate,Well,$TOT\n1,A1,5", "Column $TOT: $TOT says how"),
        ("Well,Stain\nH9,PE", "No line of the plate map fits a sample."),
        (
            "Well,Stain\nfoo,PE",
            "No line of the plate map could be used. Row 2: foo is not a well.",
        ),
    ] {
        let told = b.refused("platemap.apply", json!({ "text": text }));
        assert!(told.starts_with(start), "{told}");
    }
    assert!(
        b.refused("platemap.read", json!({}))
            .contains("text or as a path")
    );
    assert_eq!(b.labels("Stain"), ["-"; 12]);
}

#[test]
fn plates_with_one_keyword_are_told_apart_by_name_or_group() {
    let map = "Plate,Well,Stain\n1,A1,one\n2,A1,two";
    let b = bench("names", &[("x", "Plate_001", "P01_"), ("y", "Plate_001", "P02_")]);
    let report = b.call("platemap.apply", json!({ "text": map }));
    assert_eq!(
        report["notes"][0],
        "The plates were told apart by the files' names."
    );
    assert_eq!(
        (&b.labels("Stain")[0][..], &b.labels("Stain")[6][..]),
        ("one", "two")
    );

    // The second plate alone still gets its own lines, not those of the
    // plate that its keyword names.
    let b = bench("groups", &[("x", "Plate_001", "x"), ("y", "Plate_001", "y")]);
    assert!(
        b.refused("platemap.apply", json!({ "text": map }))
            .starts_with("No sample could be told")
    );
    let ids: Vec<u64> = (6..12)
        .map(|at| b.call("samples.list", json!({}))[at]["id"].as_u64().unwrap())
        .collect();
    let second = json!({ "text": map, "samples": ids });
    assert!(
        b.refused("platemap.apply", second.clone())
            .starts_with("No sample could be told")
    );
    b.call("groups.create", json!({ "name": "Plate 2", "samples": ids }));
    b.call("platemap.apply", second);
    assert_eq!(b.labels("Stain")[6], "two");

    // Keywords that differ are enough.
    let b = bench("keywords", &[("x", "Plate_001", "x"), ("y", "Plate_002", "y")]);
    let report = b.call("platemap.apply", json!({ "text": map }));
    assert_eq!(report["matched"], 2);
    assert_eq!(b.labels("Stain")[6], "two");
}

#[test]
fn a_workbook_with_merged_cells_is_read_and_its_sheet_is_found() {
    let b = bench("excel", ONE);
    let path = b.dir.join("map.xlsx");
    let mut book = Workbook::new();
    book.add_worksheet()
        .set_name("Notes")
        .unwrap()
        .write(0, 0, "Nothing here")
        .unwrap();
    let sheet = book.add_worksheet().set_name("Layout").unwrap();
    let plain = Format::new();
    sheet.merge_range(0, 0, 0, 3, "Cell line", &plain).unwrap();
    sheet.merge_range(2, 1, 2, 3, "HeLa", &plain).unwrap();
    sheet.merge_range(3, 1, 3, 2, "K562", &plain).unwrap();
    sheet.write(5, 0, "Dose").unwrap();
    for top in [1, 5] {
        for column in 1..=3u16 {
            sheet.write(top, column, f64::from(column)).unwrap();
        }
        sheet.write(top + 1, 0, "A").unwrap();
        sheet.write(top + 2, 0, "B").unwrap();
    }
    sheet.write(6, 1, 0.1 + 0.2).unwrap();
    sheet.write(6, 2, 100).unwrap();
    book.save(&path).unwrap();

    let preview = b.call("platemap.read", json!({ "path": path }));
    assert_eq!(preview["sheet"], "Layout");
    assert_eq!(preview["shape"], "layout");
    b.call("platemap.apply", json!({ "path": path, "sheet": "Layout" }));
    assert_eq!(
        b.labels("Cell line"),
        ["HeLa", "HeLa", "HeLa", "K562", "K562", "-"]
    );
    assert_eq!(b.labels("Dose"), ["0.3", "100", "-", "-", "-", "-"]);
    assert!(
        b.refused("platemap.read", json!({ "path": path, "sheet": "Notes" }))
            .starts_with("No plate map")
    );
    assert!(
        b.refused("platemap.read", json!({ "path": path, "sheet": "X" }))
            .contains("no sheet X")
    );
}

#[test]
fn the_list_to_fill_in_comes_back_also_when_files_share_their_names() {
    let b = bench(
        "roundtrip",
        &[("first", "Plate_001", ""), ("second", "Plate_001", "")],
    );
    let written = b.call("platemap.write", json!({ "path": b.dir.join("list") }));
    assert_eq!(written["columns"], json!(["Cell line", "Stain", "Dose"]));
    let path = written["path"].as_str().unwrap();
    let mut book = open_workbook_auto(path).unwrap();
    let range = book.worksheet_range_at(0).unwrap().unwrap();
    assert_eq!(range.get_value((7, 1)), Some(&Data::String("second".into())));
    let mut lines = Vec::new();
    for (at, row) in range.rows().enumerate() {
        let mut cells: Vec<String> = row.iter().map(ToString::to_string).collect();
        cells.resize(6, String::new());
        if at > 0 {
            cells[4] = format!("s{at}");
        }
        lines.push(cells.join("\t"));
    }
    let report = b.call("platemap.apply", json!({ "text": lines.join("\n") }));
    assert_eq!(report["columns"], json!(["Cell line", "Stain", "Dose"]));
    let wanted: Vec<String> = (1..=12).map(|at| format!("s{at}")).collect();
    assert_eq!(b.labels("Stain"), wanted);
    assert!(
        b.refused("platemap.write", json!({ "path": "x.csv" }))
            .contains(".xlsx")
    );
}

#[test]
fn the_assistant_reads_applies_and_lists_a_map() {
    let b = bench("tools", ONE);
    let map = json!({ "text": "Well,Stain\nA1,PE\nA2,APC", "plate": "Plate_001" });
    let read = b.tool("read_plate_map", map.clone());
    assert_eq!(read["ready"], true);
    assert_eq!(read["columns"], json!(["id", "well", "plate", "Stain"]));
    assert_eq!(read["rows"][1][3], "APC");
    let applied = b.tool("apply_plate_map", map);
    assert_eq!(applied["changes"]["set"], 2);
    let listed = b.tool("list_samples", json!({ "fields": ["plate_map", "date"] }));
    assert_eq!(
        listed["columns"],
        json!(["id", "name", "well", "plate", "events", "date", "Stain"])
    );
    assert_eq!(listed["rows"][0][6], "PE");
    // The usual results table begins with what the map says.
    b.call(
        "gates.add",
        json!({ "sample": listed["rows"][0][0], "name": "Cells", "gate": { "type": "range", "x": 0, "range": { "min": 0.0 } } }),
    );
    let table = b.tool("results_table", json!({ "plate": "Plate_001" }));
    assert_eq!(table["plate_map"], json!(["Stain"]));
    let shown = b.tool("preview_table", json!({ "id": table["table"] }));
    assert_eq!(shown["headers"][0], "Stain", "{}", shown["headers"]);
    assert!(shown["rows"][1].to_string().contains("APC"));
    let path = b.dir.join("list.xlsx");
    b.tool("write_plate_list", json!({ "path": path }));
    assert!(call_tool(&b.session, "mcp", "write_plate_list", json!({ "path": path })).held);
}
