//! Tables computed from samples and exported to real files, then read back.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use calamine::{Data, Reader, Xlsx, open_workbook};
use flowgo_gate::{Columns, Gate, GatingTree, PopulationId, Scale, Scales};
use flowgo_table::{
    Cell, ColumnDefinition, CsvFile, MemoryTable, NumberStyle, SampleInput, StatisticKind, TableDefinition,
    TableOptions, TableRun, TableSink, Value, XlsxFile, no_keywords,
};

/// A folder for one test's files, emptied first.
fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("flowgo-table-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

/// The cells of the first sheet of an .xlsx file, as (is a number, text).
fn read_xlsx(path: &std::path::Path) -> (String, Vec<Vec<(bool, String)>>) {
    let mut workbook: Xlsx<_> = open_workbook(path).unwrap();
    let name = workbook.sheet_names().first().cloned().unwrap();
    let range = workbook.worksheet_range(&name).unwrap();
    let rows = range
        .rows()
        .map(|row| {
            row.iter()
                .map(|cell| match cell {
                    Data::Empty => (false, String::new()),
                    Data::String(text) => (false, text.clone()),
                    Data::Float(value) => (true, format!("{value}")),
                    Data::Int(value) => (true, format!("{value}")),
                    other => panic!("unexpected cell {other:?}"),
                })
                .collect()
        })
        .collect();
    (name, rows)
}

/// A sample of `events` events on two parameters. Half are inside the
/// "Cells" gate, and a tenth of those are inside "Cells/Bright".
struct Sample {
    name: String,
    tree: GatingTree,
    scales: Scales,
    parameters: Vec<String>,
    events: Columns,
}

fn sample(name: &str, events: usize, with_bright: bool) -> Sample {
    let x: Vec<f64> = (0..events)
        .map(|i| if i % 2 == 0 { 50_000.0 } else { 200_000.0 })
        .collect();
    let y: Vec<f64> = (0..events)
        .map(|i| if i % 20 == 0 { 900.0 } else { 100.0 })
        .collect();
    let scales = Scales::new()
        .with(0, Scale::linear(0.0, 262_144.0).unwrap())
        .with(1, Scale::linear(0.0, 1024.0).unwrap());
    let mut tree = GatingTree::new();
    let square = |x0, x1, y0, y1| vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
    tree.add_gate(
        PopulationId(1),
        "Cells",
        None,
        Gate::polygon(0, 1, square(20_000.0, 100_000.0, 0.0, 1000.0)),
    )
    .unwrap();
    if with_bright {
        let bright = Gate::polygon(0, 1, square(20_000.0, 100_000.0, 500.0, 1000.0));
        tree.add_gate(PopulationId(2), "Bright", Some(PopulationId(1)), bright)
            .unwrap();
    }
    Sample {
        name: name.to_owned(),
        tree,
        scales,
        parameters: vec!["FSC-A".into(), "B1-A".into()],
        events: Columns::new(vec![x, y]).unwrap(),
    }
}

fn add<K: TableSink>(
    run: &mut TableRun<'_, K>,
    sample: &mut Sample,
    keywords: &dyn Fn(&str) -> Option<String>,
) {
    run.add_sample(SampleInput {
        name: &sample.name,
        tree: &sample.tree,
        scales: &sample.scales,
        parameters: &sample.parameters,
        keywords,
        source: &mut sample.events,
    })
    .unwrap();
}

fn table() -> TableDefinition {
    TableDefinition::new("Bright cells")
        .with(ColumnDefinition::statistic("Cells", StatisticKind::FreqOfParent))
        .with(ColumnDefinition::statistic(
            "Cells/Bright",
            StatisticKind::FreqOfParent,
        ))
        .with(ColumnDefinition::statistic("Cells/Bright", StatisticKind::Count))
        .with(ColumnDefinition::statistic_of(
            "Cells/Bright",
            StatisticKind::Mean,
            "B1-A",
        ))
        .with(ColumnDefinition::statistic(
            "Cells/Bright",
            StatisticKind::FreqOf("Cells".into()),
        ))
        .with(ColumnDefinition::statistic_of(
            "Cells",
            StatisticKind::Median,
            "No such parameter",
        ))
        .with(ColumnDefinition::keyword("$WELLID"))
        .with(ColumnDefinition {
            hidden: true,
            ..ColumnDefinition::statistic("Cells", StatisticKind::Count)
        })
}

#[test]
fn a_table_is_computed_from_samples_and_exported_both_ways() {
    let table = table();
    let folder = folder("both");
    let well = |well: &'static str| move |keyword: &str| (keyword == "$WELLID").then(|| well.to_owned());

    let expected: Vec<Vec<(bool, &str)>> = vec![
        vec![
            (false, ""),
            (false, "Cells | Freq. of Parent"),
            (false, "Cells/Bright | Freq. of Parent"),
            (false, "Cells/Bright | Count"),
            (false, "Cells/Bright | Mean (B1-A)"),
            (false, "Cells/Bright | Freq. of Cells"),
            (false, "Cells | Median (No such parameter)"),
            (false, "$WELLID"),
        ],
        vec![
            (false, "A01, first"),
            (false, "50.0 %"),
            (false, "10.0 %"),
            (true, "100"),
            (true, "900"),
            (false, "10.0 %"),
            (false, ""),
            (false, "A1"),
        ],
        // This sample has no "Bright" population: its cells stay empty.
        vec![
            (false, "A02"),
            (false, "50.0 %"),
            (false, ""),
            (false, ""),
            (false, ""),
            (false, ""),
            (false, ""),
            (false, "A2"),
        ],
        vec![
            (false, "A03"),
            (false, "50.0 %"),
            (false, "10.0 %"),
            (true, "5"),
            (true, "900"),
            (false, "10.0 %"),
            (false, ""),
            (false, "A3"),
        ],
        vec![
            (false, "Mean"),
            (false, "50.0 %"),
            (false, "10.0 %"),
            (true, "52.5"),
            (true, "900"),
            (false, "10.0 %"),
            (false, ""),
            (false, ""),
        ],
        vec![
            (false, "SD"),
            (false, "0.00 %"),
            (false, "0.00 %"),
            (true, "67.2"),
            (true, "0"),
            (false, "0.00 %"),
            (false, ""),
            (false, ""),
        ],
    ];

    let mut samples = [
        sample("A01, first", 2000, true),
        sample("A02", 400, false),
        sample("A03", 100, true),
    ];
    let wells = ["A1", "A2", "A3"];

    let xlsx = folder.join("table.xlsx");
    let mut run = TableRun::start(&table, TableOptions::default(), XlsxFile::create(&xlsx).unwrap()).unwrap();
    for (sample, name) in samples.iter_mut().zip(wells) {
        add(&mut run, sample, &well(name));
    }
    assert!(
        !xlsx.exists(),
        "the file takes its name only when the export finishes"
    );
    run.finish().unwrap();
    let (sheet, rows) = read_xlsx(&xlsx);
    assert_eq!(sheet, "Sheet0");
    let rows: Vec<Vec<(bool, &str)>> = rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|(number, text)| (*number, text.as_str()))
                .collect()
        })
        .collect();
    assert_eq!(rows, expected);

    let csv = folder.join("table.csv");
    let mut run = TableRun::start(&table, TableOptions::default(), CsvFile::create(&csv).unwrap()).unwrap();
    for (sample, name) in samples.iter_mut().zip(wells) {
        add(&mut run, sample, &well(name));
    }
    run.finish().unwrap();
    let text = std::fs::read_to_string(&csv).unwrap();
    let lines: Vec<&str> = text.split("\r\n").collect();
    assert_eq!(lines.len(), 7, "six rows and the end of the last line");
    assert_eq!(lines[1], "\"A01, first\",50.0 %,10.0 %,100,900,10.0 %,,A1");
    assert_eq!(lines[2], "A02,50.0 %,,,,,,A2");
    assert_eq!(lines[5], "SD,0.00 %,0.00 %,67.2,0.00,0.00 %,,");

    // Nothing else is left in the folder: no temporary or partial files.
    let mut left: Vec<String> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    assert_eq!(left, ["table.csv", "table.xlsx"]);
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn numbers_can_be_exported_in_full() {
    let table = TableDefinition::new("T")
        .with(ColumnDefinition::statistic("Cells", StatisticKind::FreqOfParent))
        .with(ColumnDefinition::statistic_of(
            "Cells",
            StatisticKind::Mean,
            "B1-A",
        ));
    let options = TableOptions {
        numbers: NumberStyle::Full,
        summary_rows: false,
    };
    let mut run = TableRun::start(&table, options, MemoryTable::default()).unwrap();
    add(&mut run, &mut sample("A01", 2000, true), &no_keywords);
    let out = run.finish().unwrap();
    assert_eq!(out.rows.len(), 2);
    assert_eq!(out.rows[1][0], Cell::Text("A01".into()));
    // A number, not text with a percent sign, and not rounded.
    assert_eq!(
        out.rows[1][1],
        Cell::Number {
            value: 50.0,
            text: "50".into()
        }
    );
    // The mean of 900 a hundred times and 100 nine hundred times.
    let Cell::Number { value, text } = &out.rows[1][2] else {
        panic!("not a number: {:?}", out.rows[1][2]);
    };
    assert!((value - 180.0).abs() < 1e-9);
    assert_eq!(text.parse::<f64>().ok(), Some(*value));
}

#[test]
fn a_thousand_samples_and_more_stream_to_excel_and_csv() {
    // 2,500 rows of 40 columns, written a row at a time and read back.
    let mut table = TableDefinition::new("Wide");
    for column in 0..40 {
        table = table.with(ColumnDefinition::statistic(
            format!("P{column}"),
            StatisticKind::FreqOfParent,
        ));
    }
    let folder = folder("many");
    let row = |sample: usize| -> Vec<Value> {
        (0..40)
            .map(|column| Value::Number(((sample * 37 + column * 11) % 1000) as f64 / 10.0))
            .collect()
    };

    let xlsx = folder.join("many.xlsx");
    let csv = folder.join("many.csv");
    let mut to_xlsx =
        TableRun::start(&table, TableOptions::default(), XlsxFile::create(&xlsx).unwrap()).unwrap();
    let mut to_csv =
        TableRun::start(&table, TableOptions::default(), CsvFile::create(&csv).unwrap()).unwrap();
    for sample in 0..2500 {
        let values = row(sample);
        to_xlsx.add_row(&format!("Sample {sample}"), &values).unwrap();
        to_csv.add_row(&format!("Sample {sample}"), &values).unwrap();
    }
    to_xlsx.finish().unwrap();
    to_csv.finish().unwrap();

    let (_, rows) = read_xlsx(&xlsx);
    let text = std::fs::read_to_string(&csv).unwrap();
    let lines: Vec<&str> = text.split("\r\n").collect();
    assert_eq!(rows.len(), 2503);
    assert_eq!(lines.len(), 2504);
    for (cells, line) in rows.iter().zip(&lines) {
        let joined: Vec<&str> = cells.iter().map(|(_, text)| text.as_str()).collect();
        assert_eq!(joined.join(","), *line);
    }
    assert_eq!(rows[2500][0].1, "Sample 2499");
    assert_eq!(rows[2501][0].1, "Mean");
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn an_abandoned_export_leaves_the_old_file_alone() {
    let table = TableDefinition::new("T").with(ColumnDefinition::statistic("Cells", StatisticKind::Count));
    let folder = folder("abandoned");
    for name in ["old.xlsx", "old.csv"] {
        let path = folder.join(name);
        std::fs::write(&path, b"the last good export").unwrap();
        if name.ends_with("xlsx") {
            let mut run =
                TableRun::start(&table, TableOptions::default(), XlsxFile::create(&path).unwrap()).unwrap();
            run.add_row("a", &[Value::Number(1.0)]).unwrap();
            drop(run);
        } else {
            let mut run =
                TableRun::start(&table, TableOptions::default(), CsvFile::create(&path).unwrap()).unwrap();
            run.add_row("a", &[Value::Number(1.0)]).unwrap();
            drop(run);
        }
        assert_eq!(std::fs::read(&path).unwrap(), b"the last good export");
    }
    assert_eq!(
        std::fs::read_dir(&folder).unwrap().count(),
        2,
        "no partial files stay behind"
    );

    // A folder that does not exist is an error, not a panic.
    assert!(XlsxFile::create(folder.join("missing").join("t.xlsx")).is_err());
    assert!(CsvFile::create(folder.join("missing").join("t.csv")).is_err());
    std::fs::remove_dir_all(&folder).unwrap();
}
