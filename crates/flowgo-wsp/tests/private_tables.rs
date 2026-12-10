//! Exports the tables of FlowJo workspaces and compares them with the
//! files FlowJo itself exported, cell by cell.
//!
//! Each export is paired with the table of its workspace that has its
//! columns and its rows. That table is then built twice, both times from
//! the definition [`Table::definition`](flowgo_wsp::Table::definition)
//! gives and for the samples of
//! [`Workspace::table_samples`](flowgo_wsp::Workspace::table_samples):
//!
//! * From the counts and statistics FlowJo stored in the workspace. Every
//!   cell must equal FlowJo's export: the headers, the sample rows, the Mean
//!   and SD rows, and which cells are numbers and which are text. This is
//!   checked on the table engine's rows and on the cells read back from the
//!   `.xlsx` file it writes.
//! * From the FCS files, the way FlowGo exports a table: the samples are
//!   matched to their files, gated, and written to an `.xlsx` file, which
//!   is read back. A cell may differ from FlowJo's by one step of its last
//!   digit, because FlowGo's geometric mean agrees with FlowJo's to about
//!   seven digits, not to the last one, and a value next to a rounding
//!   boundary can then fall on the other side. Such cells are counted. Any
//!   other difference fails the test.
//!
//! Lab data is private and never committed. With `FLOWGO_TABLES` unset, the
//! test passes without doing anything.
//!
//! ```text
//! FLOWGO_TABLES="experiment.wsp|first table.xls;experiment.wsp|second table.xls" \
//!   FLOWGO_WSP_FCS="/data/plate1;/data/more" \
//!   cargo test --release -p flowgo-wsp --test private_tables -- --nocapture
//! ```
//!
//! `FLOWGO_TABLES` lists pairs separated by `;`, each a workspace and an
//! export of one of its tables (`.xls` or `.xlsx`) separated by `|`.
//! `FLOWGO_WSP_FCS` lists the folders of the FCS files, as for
//! `private_workspaces.rs`; without it only the first of the two checks is
//! made. Only counts are printed: no names, paths or values.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::fs::File;
use std::path::{Path, PathBuf};

use calamine::{Data, Reader, open_workbook_auto};
use common::{fcs_files, load};
use flowgo_fcs::FcsFile;
use flowgo_gate::Columns;
use flowgo_table::{
    Cell, ColumnValue, MemoryTable, SampleInput, StatisticKind, TableDefinition, TableError, TableOptions,
    TableRun, TableSink, Value, XlsxFile,
};
use flowgo_wsp::{
    Binder, FileIdentity, Link, Sample, Workspace, read_file, read_keywords, relink, statistic_key,
};

/// Both outputs of one table, fed the same rows.
struct Both {
    memory: MemoryTable,
    xlsx: XlsxFile,
}

impl TableSink for Both {
    fn write_row(&mut self, cells: &[Cell]) -> Result<(), TableError> {
        self.memory.write_row(cells)?;
        self.xlsx.write_row(cells)
    }

    fn finish(&mut self) -> Result<(), TableError> {
        self.xlsx.finish()
    }
}

/// A workspace with the FCS file found for each of its samples.
struct Opened {
    path: String,
    workspace: Workspace,
    links: Vec<Link>,
}

/// A cell as (is a number, value or text).
type Seen = (bool, String);

fn written(cell: &Cell) -> Seen {
    match cell {
        Cell::Number { value, .. } => (true, format!("{value}")),
        other => (false, other.text().to_owned()),
    }
}

fn read_cell(cell: &Data) -> Seen {
    match cell {
        Data::Float(value) => (true, format!("{value}")),
        Data::Int(value) => (true, format!("{value}")),
        Data::String(text) => (false, text.clone()),
        _ => (false, String::new()),
    }
}

/// The first sheet of an Excel file, and its name.
fn read_sheet(path: &Path) -> (String, Vec<Vec<Seen>>) {
    let mut workbook = open_workbook_auto(path).expect("the Excel file opens");
    let sheet = workbook.sheet_names().first().cloned().unwrap_or_default();
    let range = workbook.worksheet_range(&sheet).expect("its first sheet reads");
    let rows = range
        .rows()
        .map(|row| row.iter().map(read_cell).collect())
        .collect();
    (sheet, rows)
}

fn seen(table: &MemoryTable) -> Vec<Vec<Seen>> {
    table
        .rows
        .iter()
        .map(|row| row.iter().map(written).collect())
        .collect()
}

/// The table of the workspace that FlowJo's export shows: the first whose
/// headers are the export's first row and whose samples are its first
/// column, down to the Mean and SD rows.
fn table_of<'a>(
    workspace: &'a Workspace,
    theirs: &[Vec<Seen>],
) -> Option<(TableDefinition, Vec<&'a Sample>)> {
    let headers: Vec<&str> = theirs.first()?.iter().skip(1).map(|c| c.1.as_str()).collect();
    let names: Vec<&str> = theirs
        .iter()
        .skip(1)
        .filter_map(|row| row.first())
        .map(|c| c.1.as_str())
        .collect();
    let names = names.strip_suffix(&["Mean", "SD"])?;
    workspace.tables().into_iter().find_map(|table| {
        let import = table.definition();
        let samples = workspace.table_samples(&table);
        let same = import.left_out.is_empty()
            && import.definition.headers() == headers
            && samples.iter().map(|s| s.name.as_str()).eq(names.iter().copied());
        same.then_some((import.definition, samples))
    })
}

/// The row FlowJo's own stored counts and statistics give for a sample.
fn stored_row(definition: &TableDefinition, sample: &Sample) -> Result<Vec<Value>, String> {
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
        let node = (0..sample.populations.len())
            .find(|&at| sample.path(at).join("/") == *population)
            .map(|at| &sample.populations[at])
            .ok_or("a column's population is not in the sample")?;
        let count = node.count.ok_or("FlowJo stored no count")? as f64;
        let value = match statistic {
            StatisticKind::Count => count,
            StatisticKind::FreqOfParent => {
                let parent = match node.parent {
                    Some(parent) => sample.populations[parent].count,
                    None => sample.event_count,
                };
                100.0 * count / parent.ok_or("FlowJo stored no count of the parent")? as f64
            }
            other => {
                let key = statistic_key(&other.flowjo_name());
                node.statistics
                    .iter()
                    .find(|s| {
                        statistic_key(&s.name) == key
                            && s.parameter == parameter.as_deref().unwrap_or_default()
                    })
                    .and_then(|s| s.value)
                    .ok_or("FlowJo stored no such statistic")?
            }
        };
        row.push(Value::Number(value));
    }
    Ok(row)
}

/// Gates one sample from its FCS file as the workspace defines it and adds
/// its row.
fn add_sample<K: TableSink>(
    run: &mut TableRun<'_, K>,
    definition: &TableDefinition,
    opened: &Opened,
    sample: &Sample,
    fcs: &Path,
    binder: &mut Binder,
) -> Result<(), String> {
    let workspace = &opened.workspace;
    let file = FcsFile::open(fcs).map_err(|e| e.to_string())?;
    // Bind once to learn which parameters the gates and the table use, then
    // again against just those, so that only they are loaded.
    let names = workspace.parameter_names(sample);
    let used = binder.bind_for_table(sample, &names, definition).parameters;
    let loaded: Vec<String> = used.iter().map(|&id| names[id].clone()).collect();
    let binding = binder.bind_for_table(sample, &loaded, definition);
    let mut events = Columns::new(load(workspace, sample, &file, &used)?).map_err(|e| e.to_string())?;
    // FlowJo shows a keyword as it copied it into the workspace.
    let keywords = |wanted: &str| {
        let mut source = File::open(&opened.path).ok()?;
        let mut found = None;
        read_keywords(&mut source, sample, |name, value| {
            if name == wanted {
                found = Some(value.to_owned());
            }
        })
        .ok()?;
        found
    };
    run.add_sample(SampleInput {
        name: &sample.name,
        tree: &binding.tree,
        scales: &binding.scales,
        parameters: &loaded,
        keywords: &keywords,
        source: &mut events,
    })
    .map_err(|e| e.to_string())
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
                _ => problems.push(format!("{what} row {row} column {column} differs")),
            }
        }
    }
    equal
}

#[test]
fn workspace_tables_export_as_flowjo_exported_them() {
    let Ok(pairs) = std::env::var("FLOWGO_TABLES") else {
        eprintln!("FLOWGO_TABLES is not set: no private tables checked");
        return;
    };
    let files: Option<Vec<(PathBuf, FileIdentity)>> = match std::env::var("FLOWGO_WSP_FCS") {
        Ok(folders) => Some(fcs_files(&folders)),
        Err(_) => {
            println!("FLOWGO_WSP_FCS is not set: only FlowJo's stored statistics are checked");
            None
        }
    };
    let identities: Vec<FileIdentity> = files
        .iter()
        .flatten()
        .map(|(_, identity)| identity.clone())
        .collect();
    let folder = std::env::temp_dir().join(format!("flowgo-wsp-tables-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("make a folder for the exports");

    let mut workspaces: Vec<Opened> = Vec::new();
    let mut binder = Binder::new();
    let mut failed = false;
    for (at, pair) in pairs.split(';').filter(|p| !p.is_empty()).enumerate() {
        let (workspace_path, export) = pair
            .split_once('|')
            .expect("each entry of FLOWGO_TABLES is <workspace>|<export>");
        if !workspaces.iter().any(|w| w.path == workspace_path) {
            let workspace = read_file(workspace_path).expect("the workspace reads");
            let links = relink(&workspace.samples, &identities);
            workspaces.push(Opened {
                path: workspace_path.to_owned(),
                workspace,
                links,
            });
        }
        let opened = workspaces
            .iter()
            .find(|w| w.path == workspace_path)
            .expect("the workspace was opened");
        let workspace = &opened.workspace;

        let (_, theirs) = read_sheet(Path::new(export));
        let cells: usize = theirs.iter().map(Vec::len).sum();
        let number = at + 1;
        let Some((definition, samples)) = table_of(workspace, &theirs) else {
            println!("export {number}: MISMATCH no table of the workspace has its columns and rows");
            failed = true;
            continue;
        };
        let mut problems = Vec::new();

        // From the statistics FlowJo stored: every cell must be equal.
        let stored_file = folder.join(format!("stored-{number}.xlsx"));
        let sink = Both {
            memory: MemoryTable::default(),
            xlsx: XlsxFile::create(&stored_file).expect("start the export"),
        };
        let mut run = TableRun::start(&definition, TableOptions::default(), sink).expect("start the table");
        for (row, sample) in samples.iter().enumerate() {
            let added = stored_row(&definition, sample)
                .and_then(|values| run.add_row(&sample.name, &values).map_err(|e| e.to_string()));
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
        let (sheet, ours) = read_sheet(&stored_file);
        let stored_xlsx = compare(
            "from stored statistics, .xlsx",
            &theirs,
            &ours,
            None,
            &mut problems,
        );
        if sheet != "Sheet0" {
            problems.push("the sheet is not named Sheet0".into());
        }
        println!(
            "export {number}: {} samples, {cells} cells in FlowJo's file",
            samples.len()
        );
        println!(
            "  from FlowJo's stored statistics: {stored} equal, and {stored_xlsx} equal in the .xlsx file"
        );

        // From the FCS files, to an .xlsx file: equal, or one step of the
        // last digit apart.
        if let Some(files) = &files {
            let gated_file = folder.join(format!("gated-{number}.xlsx"));
            let sink = XlsxFile::create(&gated_file).expect("start the export");
            let mut run =
                TableRun::start(&definition, TableOptions::default(), sink).expect("start the table");
            for (row, sample) in samples.iter().enumerate() {
                let link = workspace
                    .samples
                    .iter()
                    .position(|s| s.id == sample.id)
                    .map(|index| &opened.links[index]);
                let added = match link {
                    Some(Link::Found { file, .. }) => add_sample(
                        &mut run,
                        &definition,
                        opened,
                        sample,
                        &files[*file].0,
                        &mut binder,
                    ),
                    Some(Link::Ambiguous(_)) => Err("more than one FCS file fits".into()),
                    _ => Err("no FCS file fits".into()),
                };
                if let Err(problem) = added {
                    problems.push(format!("sample {row}: {problem}"));
                }
            }
            let gated = run.rows();
            run.finish().expect("finish the export");
            let (_, ours) = read_sheet(&gated_file);
            let mut near = 0;
            let equal = compare("from FCS files", &theirs, &ours, Some(&mut near), &mut problems);
            println!(
                "  from the FCS files, {gated} samples gated: {equal} equal in the .xlsx file, {near} one step of the last digit apart"
            );
            failed |= gated == 0;
        }

        for problem in problems.iter().take(20) {
            println!("  MISMATCH {problem}");
        }
        failed |= !problems.is_empty() || samples.is_empty();
    }
    let _ = std::fs::remove_dir_all(&folder);
    assert!(!failed, "the tables differ from FlowJo's, see the lines above");
}
