//! Rebuilds tables that FlowJo exported, from the FCS files, and compares
//! them with FlowJo's own files cell by cell.
//!
//! `tools/reference/tables/table_cases.py` pairs each exported table with
//! its definition in the workspace and with the gates, the stored statistics
//! and the FCS file of every sample. Each table is then built twice:
//!
//! * From the counts and statistics FlowJo stored in the workspace. Every
//!   cell must equal FlowJo's export: the headers, the sample rows, the Mean
//!   and SD rows, and which cells are numbers and which are text. This is
//!   checked on the table engine's rows and on the cells read back from the
//!   `.xlsx` file it writes.
//! * From the FCS files, gated by FlowGo. A cell may differ from FlowJo's by
//!   one step of its last digit, because FlowGo's geometric mean agrees with
//!   FlowJo's to about seven digits, not to the last one, and a value next
//!   to a rounding boundary can then fall on the other side. Such cells are
//!   counted and listed. Any other difference fails the test.
//!
//! Lab data is private and never committed. With `FLOWGO_TABLE_CASES` unset,
//! the test passes without doing anything.
//!
//! ```text
//! python3 -I tools/reference/tables/table_cases.py /tmp/tables.json \
//!     --table "Plate 1.wsp" "Table name" export.xls --manifest manifest.csv
//! FLOWGO_TABLE_CASES=/tmp/tables.json cargo test --release -p flowgo-table --test private_exports -- --nocapture
//! ```

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;

use calamine::{Data, Reader, Xlsx, open_workbook};
use flowgo_fcs::FcsFile;
use flowgo_fcs::scale::flowjo_value;
use flowgo_gate::{BiexSettings, Columns, Gate, GatingTree, PopulationId, Scale, Scales};
use flowgo_table::{
    Cell, ColumnDefinition, ColumnValue, MemoryTable, SampleInput, StatisticKind, TableDefinition,
    TableOptions, TableRun, TableSink, XlsxFile, no_keywords,
};
use serde_json::Value;

/// Both outputs of one table, fed the same rows.
struct Both {
    memory: MemoryTable,
    xlsx: XlsxFile,
}

impl TableSink for Both {
    fn write_row(&mut self, cells: &[Cell]) -> Result<(), flowgo_table::TableError> {
        self.memory.write_row(cells)?;
        self.xlsx.write_row(cells)
    }

    fn finish(&mut self) -> Result<(), flowgo_table::TableError> {
        self.xlsx.finish()
    }
}

fn definition(table: &Value) -> Result<TableDefinition, String> {
    let mut definition = TableDefinition::new("table");
    for column in table["columns"].as_array().ok_or("no columns")? {
        let text = |key: &str| column[key].as_str().filter(|text| !text.is_empty());
        let value = match text("keyword") {
            Some(keyword) if column["value_type"] == "keyword" => ColumnValue::Keyword(keyword.to_owned()),
            _ => {
                let name = text("statistic").ok_or("a column without a statistic")?;
                let statistic =
                    StatisticKind::from_flowjo(name, text("ancestor"), column["percent"].as_f64())
                        .ok_or_else(|| format!("no statistic for {name}"))?;
                let parameter = text("parameter").filter(|_| statistic.needs_parameter());
                ColumnValue::Statistic {
                    population: text("path").unwrap_or_default().to_owned(),
                    statistic,
                    parameter: parameter.map(str::to_owned),
                }
            }
        };
        definition = definition.with(ColumnDefinition {
            value,
            rename: text("rename").map(str::to_owned),
            hidden: column["hidden"].as_bool().unwrap_or(false),
        });
    }
    Ok(definition)
}

fn scale_of(value: &Value) -> Option<Scale> {
    let number = |key: &str| value[key].as_f64();
    match value["kind"].as_str()? {
        "linear" => Scale::linear(number("min")?, number("max")?).ok(),
        "biex" => Scale::biex(BiexSettings {
            pos: number("pos")?,
            neg: number("neg")?,
            width_basis: number("width")?,
            max_range: number("max")?,
        })
        .ok(),
        _ => None,
    }
}

/// Gates one sample as the workspace defines it and adds its row.
fn add_sample(
    run: &mut TableRun<'_, MemoryTable>,
    definition: &TableDefinition,
    sample: &Value,
) -> Result<(), String> {
    let file = FcsFile::open(sample["fcs"].as_str().ok_or("a sample without an FCS file")?)
        .map_err(|e| e.to_string())?;
    let rescale = sample["rescale"].as_f64().unwrap_or(1.0);

    // The engine's parameter ids are positions in `names`.
    let mut names: Vec<String> = Vec::new();
    let mut columns: Vec<usize> = Vec::new();
    let mut scales = Scales::new();
    let mut id_of = |name: &str| -> Result<usize, String> {
        if let Some(id) = names.iter().position(|n| n == name) {
            return Ok(id);
        }
        columns.push(
            file.parameter_index(name)
                .ok_or("a parameter the FCS file does not have")?,
        );
        names.push(name.to_owned());
        let id = names.len() - 1;
        scales.set(
            id,
            scale_of(&sample["scales"][name]).ok_or("an axis scale the test cannot build")?,
        );
        Ok(id)
    };

    let mut tree = GatingTree::new();
    let mut ids: BTreeMap<&str, PopulationId> = BTreeMap::new();
    for (at, population) in sample["populations"]
        .as_array()
        .ok_or("no populations")?
        .iter()
        .enumerate()
    {
        let gate = &population["gate"];
        if gate["type"] != "polygon" {
            return Err("a gate that is not a polygon".into());
        }
        let x = id_of(gate["x"].as_str().ok_or("no x")?)?;
        let y = id_of(gate["y"].as_str().ok_or("no y")?)?;
        let vertices = gate["vertices"].as_array().ok_or("no vertices")?;
        let vertices = vertices
            .iter()
            .map(|v| Some([v[0].as_f64()?, v[1].as_f64()?]))
            .collect::<Option<Vec<_>>>();
        let resolution =
            u32::try_from(gate["resolution"].as_u64().unwrap_or(256)).map_err(|e| e.to_string())?;
        let mut gate =
            Gate::polygon(x, y, vertices.ok_or("a vertex that is not a point")?).with_resolution(resolution);
        gate.inverted = population["gate"]["inverted"].as_bool().unwrap_or(false);
        let path = population["path"].as_str().ok_or("no path")?;
        let parent = match population["parent"].as_str() {
            Some(parent) => Some(*ids.get(parent).ok_or("a population before its parent")?),
            None => None,
        };
        let id = PopulationId(at as u64);
        let name = path.rsplit('/').next().unwrap_or(path);
        tree.add_gate(id, name, parent, gate).map_err(|e| e.to_string())?;
        ids.insert(path, id);
    }
    for column in definition.visible() {
        if let ColumnValue::Statistic {
            parameter: Some(parameter),
            ..
        } = &column.value
        {
            id_of(parameter)?;
        }
    }

    let values = file.read_columns::<f64>(&columns).map_err(|e| e.to_string())?;
    let values = values
        .into_iter()
        .map(|c| c.into_iter().map(|v| flowjo_value(v, rescale)).collect())
        .collect();
    let mut source = Columns::new(values).map_err(|e| e.to_string())?;
    run.add_sample(SampleInput {
        name: sample["name"].as_str().ok_or("no name")?,
        tree: &tree,
        scales: &scales,
        parameters: &names,
        keywords: &no_keywords,
        source: &mut source,
    })
    .map_err(|e| e.to_string())
}

/// The row FlowJo's own stored counts and statistics give for a sample.
fn stored_row(definition: &TableDefinition, sample: &Value) -> Result<Vec<flowgo_table::Value>, String> {
    let populations = sample["populations"].as_array().ok_or("no populations")?;
    let find = |path: &str| {
        populations.iter().find(|p| {
            p["path"]
                .as_str()
                .is_some_and(|p| p.trim_start_matches('/') == path)
        })
    };
    let mut row = Vec::new();
    for column in definition.visible() {
        let ColumnValue::Statistic {
            population,
            statistic,
            parameter,
        } = &column.value
        else {
            return Err("a keyword column".into());
        };
        let population =
            find(population.trim_start_matches('/')).ok_or("a column's population is not in the sample")?;
        let count = population["count"].as_f64().ok_or("no count")?;
        let value = match statistic {
            StatisticKind::Count => count,
            StatisticKind::FreqOfParent => {
                let parent = match population["parent"].as_str() {
                    Some(parent) => {
                        find(parent.trim_start_matches('/')).ok_or("no parent")?["count"].as_f64()
                    }
                    None => sample["events"].as_f64(),
                };
                100.0 * count / parent.ok_or("no parent count")?
            }
            other => {
                let name = other.flowjo_name();
                let stored = population["statistics"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|s| {
                        s["name"].as_str() == Some(name.as_str())
                            && s["parameter"].as_str() == parameter.as_deref()
                    });
                stored
                    .and_then(|s| s["value"].as_f64())
                    .ok_or("FlowJo stored no such statistic")?
            }
        };
        row.push(flowgo_table::Value::Number(value));
    }
    Ok(row)
}

/// A cell as (is a number, value or text), the form the case file uses.
type Seen = (bool, String);

fn expected(cell: &Value) -> Seen {
    match cell["n"].as_f64() {
        Some(number) => (true, format!("{number}")),
        None => (false, cell["s"].as_str().unwrap_or_default().to_owned()),
    }
}

fn written(cell: &Cell) -> Seen {
    match cell {
        Cell::Number { value, .. } => (true, format!("{value}")),
        other => (false, other.text().to_owned()),
    }
}

fn read_back(cell: &Data) -> Seen {
    match cell {
        Data::Float(value) => (true, format!("{value}")),
        Data::Int(value) => (true, format!("{value}")),
        Data::String(text) => (false, text.clone()),
        _ => (false, String::new()),
    }
}

/// Whether two cells differ by no more than one step of the last digit
/// FlowJo shows: 1 from 100 up, 0.1 from 10 up, 0.01 below, and one step of
/// the third digit from 500,000 up.
fn one_step_apart(theirs: &Seen, ours: &Seen) -> bool {
    let number = |cell: &Seen| cell.1.trim_end_matches(" %").parse::<f64>().ok();
    let (Some(a), Some(b)) = (number(theirs), number(ours)) else {
        return false;
    };
    let size = a.abs().max(b.abs());
    let step = if size >= flowgo_table::LARGE {
        10f64.powf(size.log10().floor() - 2.0)
    } else if size >= 100.0 {
        1.0
    } else if size >= 10.0 {
        0.1
    } else {
        0.01
    };
    theirs.0 == ours.0
        && theirs.1.ends_with(" %") == ours.1.ends_with(" %")
        && (a - b).abs() <= step * 1.000_001
}

/// Counts the cells of `ours` that equal FlowJo's. A cell that does not is
/// a problem, listed by position only, unless `near` allows it one step of
/// difference, in which case it is counted there.
fn compare(
    what: &str,
    theirs: &[Vec<Seen>],
    ours: &[Vec<Seen>],
    mut near: Option<&mut usize>,
    problems: &mut Vec<String>,
) -> usize {
    if theirs.len() != ours.len() {
        problems.push(format!(
            "{what}: {} rows, FlowJo has {}",
            ours.len(),
            theirs.len()
        ));
    }
    let mut equal = 0;
    for (row, (theirs, ours)) in theirs.iter().zip(ours).enumerate() {
        if theirs.len() != ours.len() {
            problems.push(format!(
                "{what} row {row}: {} cells, FlowJo has {}",
                ours.len(),
                theirs.len()
            ));
        }
        for (column, (theirs, ours)) in theirs.iter().zip(ours).enumerate() {
            if theirs == ours {
                equal += 1;
                continue;
            }
            match &mut near {
                Some(near) if one_step_apart(theirs, ours) => **near += 1,
                _ => problems.push(format!(
                    "{what} row {row} column {column}: {ours:?}, FlowJo has {theirs:?}"
                )),
            }
        }
    }
    equal
}

fn seen(table: &MemoryTable) -> Vec<Vec<Seen>> {
    table
        .rows
        .iter()
        .map(|row| row.iter().map(written).collect())
        .collect()
}

#[test]
fn exported_tables_equal_flowjos() {
    let Some(path) = std::env::var_os("FLOWGO_TABLE_CASES") else {
        eprintln!("FLOWGO_TABLE_CASES is not set: no private tables checked");
        return;
    };
    let text = std::fs::read_to_string(&path).expect("read the case file");
    let cases: Value = serde_json::from_str(&text).expect("parse the case file");
    let folder = std::env::temp_dir().join(format!("flowgo-table-private-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("make a folder for the exports");

    let mut failed = false;
    for (at, table) in cases["tables"].as_array().expect("tables").iter().enumerate() {
        let label = table["label"].as_str().unwrap_or("?");
        let mut problems = Vec::new();
        let theirs: Vec<Vec<Seen>> = table["expected"]
            .as_array()
            .expect("expected rows")
            .iter()
            .map(|row| row.as_array().expect("a row").iter().map(expected).collect())
            .collect();
        let cells: usize = theirs.iter().map(Vec::len).sum();
        let definition = definition(table).expect("the table's definition");
        let samples = table["samples"].as_array().expect("samples");

        // From the statistics FlowJo stored: every cell must be equal.
        let file = folder.join(format!("table-{at}.xlsx"));
        let sink = Both {
            memory: MemoryTable::default(),
            xlsx: XlsxFile::create(&file).expect("start the export"),
        };
        let mut run = TableRun::start(&definition, TableOptions::default(), sink).expect("start the table");
        for (row, sample) in samples.iter().enumerate() {
            let added = stored_row(&definition, sample).and_then(|values| {
                run.add_row(sample["name"].as_str().unwrap_or("?"), &values)
                    .map_err(|e| e.to_string())
            });
            if let Err(problem) = added {
                problems.push(format!("sample {row}: {problem}"));
            }
        }
        let done = run.finish().expect("finish the export");
        let stored = compare(
            "from stored statistics",
            &theirs,
            &seen(&done.memory),
            None,
            &mut problems,
        );
        let mut workbook: Xlsx<_> = open_workbook(&file).expect("open the exported file");
        let sheet = workbook.sheet_names().first().cloned().unwrap_or_default();
        let range = workbook.worksheet_range(&sheet).expect("read the exported sheet");
        let ours: Vec<Vec<Seen>> = range
            .rows()
            .map(|row| row.iter().map(read_back).collect())
            .collect();
        let exported = compare(".xlsx", &theirs, &ours, None, &mut problems);
        if sheet != "Sheet0" {
            problems.push(format!("the sheet is named {sheet}"));
        }

        // From the FCS files: equal, or one step of the last digit apart.
        let mut run =
            TableRun::start(&definition, TableOptions::default(), MemoryTable::default()).expect("start");
        for (row, sample) in samples.iter().enumerate() {
            if let Err(problem) = add_sample(&mut run, &definition, sample) {
                problems.push(format!("sample {row}: {problem}"));
            }
        }
        let gated = run.rows();
        let mut near = 0;
        let computed = compare(
            "from FCS files",
            &theirs,
            &seen(&run.finish().expect("finish")),
            Some(&mut near),
            &mut problems,
        );

        println!("{label}: {gated} samples, {cells} cells in FlowJo's export");
        println!("  from FlowJo's stored statistics: {stored} equal, and {exported} equal in the .xlsx file");
        println!("  from the FCS files: {computed} equal, {near} one step of the last digit apart");
        for problem in problems.iter().take(20) {
            println!("  MISMATCH {problem}");
        }
        failed |= !problems.is_empty() || gated == 0;
    }
    let _ = std::fs::remove_dir_all(&folder);
    assert!(!failed, "the tables differ from FlowJo's, see the lines above");
}
