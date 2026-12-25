//! The table editor: tables of statistics and keywords, one row per sample,
//! and their export to Excel and CSV.
//!
//! A table is stored in the journal under [`TABLE_KIND`] as one small JSON
//! object ([`TableRecord`]), so creating, changing and removing one are
//! steps of undo. A column names its population by its path of names from
//! the top of the gating tree and its parameter by its short name, as
//! FlowJo's tables do, so one table fits every sample of a group.
//!
//! Nothing a table shows is stored. Its rows are computed when it is
//! previewed or exported, one sample at a time through the event cache.
//! Numbers are written the way FlowJo writes them, with its Mean and SD rows
//! at the end (`flowgo-table`).
//!
//! Where a number rests on cells too bright for the instrument, a preview
//! marks its cell and a file has columns beside it that say so
//! ([`crate::off_scale_results`]).
//!
//! A sample that lacks a column's population, parameter or keyword gets an
//! empty cell, and one whose file cannot be read gets an empty row; the
//! reply says why, so one bad well never stops the table.
//!
//! FlowJo's tables come in with a FlowJo workspace: see `flowjo::import`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use flowgo_fcs::FcsFile;
use flowgo_journal::{CommandError, Edit, Effect, Step};
use flowgo_table::formula;
use flowgo_table::{
    Cell, ColumnDefinition, ColumnValue, CsvFile, LONG_FIELDS, LongSink, MemoryTable, NumberStyle,
    StatisticKind, TableDefinition, TableError, TableOptions, TableRun, TableSink, Value, XlsxFile,
};
use serde::{Deserialize, Serialize};

use crate::analysis::Sampled;
use crate::conditions::{self, Conditions, Place};
use crate::error::AppError;
use crate::gating::StatSpec;
use crate::off_scale_results::{
    Beside, CellMark, LIMIT_HEADER, OffScaleShare, SHARE_HEADER, beside, explain_marks, limit_cell,
    share_cell,
};
use crate::plate::{well_of_name, well_position};
use crate::session::{Open, Session, WorkspaceState, run};

/// The journal kind of a table object.
pub const TABLE_KIND: &str = "table";

/// The most columns one table can have.
const MAX_COLUMNS: usize = 500;
/// The longest table name, header or keyword name, in characters.
const MAX_NAME_CHARS: usize = 200;
/// The longest formula a column takes.
const MAX_FORMULA_CHARS: usize = 4000;
/// The most problems a reply lists; the rest are counted.
const MAX_PROBLEMS: usize = 50;
/// The most sample rows a preview shows.
const PREVIEW_ROWS: usize = 2_000;

/// The statistics a column can show, by the names `stats.compute` uses.
const STATISTICS: &[&str] = &[
    "count",
    "freq_parent",
    "freq_grandparent",
    "freq_total",
    "freq_of",
    "mean",
    "geometric_mean",
    "median",
    "percentile",
    "mode",
    "sd",
    "cv",
    "robust_sd",
    "robust_cv",
    "mad",
    "mad_percent",
];

/// One table as the workspace stores it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TableRecord {
    /// The record's format version.
    #[serde(default)]
    pub v: u32,
    /// The table's name.
    pub name: String,
    /// The columns, left to right.
    #[serde(default)]
    pub columns: Vec<ColumnRecord>,
    /// How the samples are put together, for a table with one row per
    /// condition. Without it, one row per sample.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conditions: Option<Conditions>,
}

/// One column of a table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColumnRecord {
    /// What the column shows.
    #[serde(flatten)]
    pub value: ColumnSpec,
    /// A header to use in place of the one FlowJo would build.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rename: Option<String>,
    /// A hidden column stays in the table and is left out of the preview
    /// and of exports.
    #[serde(default)]
    pub hidden: bool,
}

/// What a column shows for each sample.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ColumnSpec {
    /// A statistic of a population.
    Statistic {
        /// The population's names from the top of the gating tree; empty
        /// for all the events of the sample.
        #[serde(default)]
        path: Vec<String>,
        /// The statistic, by its `stats.compute` name.
        stat: String,
        /// The parameter's short name, for a statistic of a parameter.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parameter: Option<String>,
        /// The percentile, 0 to 100, for `percentile`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        percentile: Option<f64>,
        /// The ancestor's name, for `freq_of`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        of: Option<String>,
    },
    /// The value of one of the sample's keywords.
    Keyword {
        /// The keyword's name, in any case.
        name: String,
    },
    /// A FlowJo formula over the table's other columns, which it names by
    /// header: `<Cell column="Live | Count"/>*2` (flowgo_table::formula).
    Formula {
        /// The formula's text.
        formula: String,
    },
}

impl ColumnSpec {
    fn needs_parameter(stat: &str) -> bool {
        !matches!(
            stat,
            "count" | "freq_parent" | "freq_grandparent" | "freq_total" | "freq_of"
        )
    }

    /// The statistic as the table engine names it.
    fn statistic_kind(stat: &str, percentile: Option<f64>, of: Option<&str>) -> Option<StatisticKind> {
        Some(match stat {
            "count" => StatisticKind::Count,
            "freq_parent" => StatisticKind::FreqOfParent,
            "freq_grandparent" => StatisticKind::FreqOfGrandparent,
            "freq_total" => StatisticKind::FreqOfTotal,
            "freq_of" => StatisticKind::FreqOf(of?.to_owned()),
            "mean" => StatisticKind::Mean,
            "geometric_mean" => StatisticKind::GeometricMean,
            "median" => StatisticKind::Median,
            "percentile" => StatisticKind::Percentile(percentile?),
            "mode" => StatisticKind::Mode,
            "sd" => StatisticKind::Sd,
            "cv" => StatisticKind::Cv,
            "robust_sd" => StatisticKind::RobustSd,
            "robust_cv" => StatisticKind::RobustCv,
            "mad" => StatisticKind::MedianAbsDev,
            "mad_percent" => StatisticKind::MedianAbsDevPercent,
            _ => return None,
        })
    }

    /// A column from the table engine's definition, as FlowJo's tables
    /// come in.
    fn from_definition(value: &ColumnValue) -> ColumnSpec {
        match value {
            ColumnValue::Keyword(name) => ColumnSpec::Keyword { name: name.clone() },
            ColumnValue::Formula(formula) => ColumnSpec::Formula {
                formula: formula.clone(),
            },
            ColumnValue::Statistic {
                population,
                statistic,
                parameter,
            } => {
                let (stat, percentile, of) = match statistic {
                    StatisticKind::Count => ("count", None, None),
                    StatisticKind::FreqOfParent => ("freq_parent", None, None),
                    StatisticKind::FreqOfGrandparent => ("freq_grandparent", None, None),
                    StatisticKind::FreqOfTotal => ("freq_total", None, None),
                    StatisticKind::FreqOf(name) => ("freq_of", None, Some(name.clone())),
                    StatisticKind::Mean => ("mean", None, None),
                    StatisticKind::GeometricMean => ("geometric_mean", None, None),
                    StatisticKind::Median => ("median", None, None),
                    StatisticKind::Percentile(p) => ("percentile", Some(*p), None),
                    StatisticKind::Mode => ("mode", None, None),
                    StatisticKind::Sd => ("sd", None, None),
                    StatisticKind::Cv => ("cv", None, None),
                    StatisticKind::RobustSd => ("robust_sd", None, None),
                    StatisticKind::RobustCv => ("robust_cv", None, None),
                    StatisticKind::MedianAbsDev => ("mad", None, None),
                    StatisticKind::MedianAbsDevPercent => ("mad_percent", None, None),
                };
                ColumnSpec::Statistic {
                    path: population
                        .split('/')
                        .filter(|name| !name.is_empty())
                        .map(str::to_owned)
                        .collect(),
                    stat: stat.to_owned(),
                    parameter: parameter.clone().filter(|p| !p.is_empty()),
                    percentile,
                    of,
                }
            }
        }
    }
}

impl ColumnRecord {
    /// A column that shows a keyword.
    pub(crate) fn keyword(name: &str) -> ColumnRecord {
        ColumnRecord {
            value: ColumnSpec::Keyword {
                name: name.to_owned(),
            },
            rename: None,
            hidden: false,
        }
    }

    /// The column as the table engine needs it, for its header and the way
    /// its numbers are written.
    pub(crate) fn definition(&self) -> ColumnDefinition {
        let value = match &self.value {
            ColumnSpec::Keyword { name } => ColumnValue::Keyword(name.clone()),
            ColumnSpec::Formula { formula } => ColumnValue::Formula(formula.clone()),
            ColumnSpec::Statistic {
                path,
                stat,
                parameter,
                percentile,
                of,
            } => ColumnValue::Statistic {
                population: path.join("/"),
                statistic: ColumnSpec::statistic_kind(stat, *percentile, of.as_deref())
                    .unwrap_or(StatisticKind::Count),
                parameter: parameter.clone(),
            },
        };
        ColumnDefinition {
            value,
            rename: self.rename.clone(),
            hidden: self.hidden,
        }
    }

    /// A column from FlowJo's, as a FlowJo table comes in.
    pub(crate) fn from_definition(column: &ColumnDefinition) -> ColumnRecord {
        ColumnRecord {
            value: ColumnSpec::from_definition(&column.value),
            rename: column.rename.clone().filter(|r| !r.is_empty()),
            hidden: column.hidden,
        }
    }
}

impl TableRecord {
    /// The table as the table engine needs it.
    pub fn definition(&self) -> TableDefinition {
        TableDefinition {
            name: self.name.clone(),
            columns: self.columns.iter().map(ColumnRecord::definition).collect(),
        }
    }

    /// A table from the table engine's definition, as a FlowJo table comes
    /// in.
    pub(crate) fn from_definition(definition: &TableDefinition) -> TableRecord {
        TableRecord {
            v: 1,
            name: Some(definition.name.trim())
                .filter(|name| !name.is_empty())
                .unwrap_or("Table")
                .to_owned(),
            columns: definition
                .columns
                .iter()
                .map(ColumnRecord::from_definition)
                .collect(),
            conditions: None,
        }
    }
}

/// Lists why formula columns cannot be computed, and says whether the
/// table has a formula, which may read hidden columns.
pub(crate) fn formula_problems(definition: &TableDefinition, problems: &mut Problems) -> bool {
    let mut any = false;
    for (column, problem) in definition.columns.iter().zip(formula::check(definition)) {
        if matches!(column.value, ColumnValue::Formula(_)) {
            any = true;
            if let Some(problem) = problem {
                problems.add(format!("The formula column {}: {problem}.", column.label()));
            }
        }
    }
    any
}

fn too_long(text: &str) -> bool {
    text.chars().count() > MAX_NAME_CHARS
}

/// A table ready to store: its names trimmed, and checked.
fn checked(mut record: TableRecord) -> Result<TableRecord, AppError> {
    record.v = 1;
    record.conditions = conditions::checked(record.conditions.take())?;
    record.name = record.name.trim().to_owned();
    if record.name.is_empty() {
        return Err(AppError::invalid("A table needs a name."));
    }
    if too_long(&record.name) {
        return Err(AppError::invalid("A table's name is at most 200 characters."));
    }
    if record.columns.len() > MAX_COLUMNS {
        return Err(AppError::invalid(format!(
            "A table has at most {MAX_COLUMNS} columns."
        )));
    }
    for column in &mut record.columns {
        column.rename = column
            .rename
            .take()
            .map(|r| r.trim().to_owned())
            .filter(|r| !r.is_empty());
        if column.rename.as_deref().is_some_and(too_long) {
            return Err(AppError::invalid("A column's header is at most 200 characters."));
        }
        match &mut column.value {
            ColumnSpec::Keyword { name } => {
                *name = name.trim().to_owned();
                if name.is_empty() || too_long(name) {
                    return Err(AppError::invalid(
                        "A keyword column needs a keyword name of 1 to 200 characters.",
                    ));
                }
            }
            ColumnSpec::Formula { formula } => {
                *formula = formula.trim().to_owned();
                if formula.chars().count() > MAX_FORMULA_CHARS {
                    return Err(AppError::invalid(format!(
                        "A formula is at most {MAX_FORMULA_CHARS} characters."
                    )));
                }
                // A formula that cannot be read is kept, as FlowJo's own may
                // be: the preview and the export say why its cells are empty.
                if formula.is_empty() {
                    return Err(AppError::invalid("A formula column needs a formula."));
                }
            }
            ColumnSpec::Statistic {
                path,
                stat,
                parameter,
                percentile,
                of,
            } => {
                if !STATISTICS.contains(&stat.as_str()) {
                    return Err(AppError::invalid(format!(
                        "FlowGo has no statistic named {stat}."
                    )));
                }
                if path.iter().any(|name| name.is_empty() || too_long(name)) {
                    return Err(AppError::invalid("A population's names cannot be empty."));
                }
                *parameter = parameter
                    .take()
                    .map(|p| p.trim().to_owned())
                    .filter(|p| !p.is_empty());
                if ColumnSpec::needs_parameter(stat) {
                    if parameter.is_none() {
                        return Err(AppError::invalid(format!(
                            "The statistic {stat} needs a parameter."
                        )));
                    }
                } else {
                    *parameter = None;
                }
                if stat == "percentile" {
                    if !percentile.is_some_and(|p| (0.0..=100.0).contains(&p)) {
                        return Err(AppError::invalid("A percentile is a number from 0 to 100."));
                    }
                } else {
                    *percentile = None;
                }
                if stat == "freq_of" {
                    *of = of.take().map(|o| o.trim().to_owned()).filter(|o| !o.is_empty());
                    let Some(ancestor) = of.as_deref() else {
                        return Err(AppError::invalid(
                            "A frequency of an ancestor needs the ancestor's name.",
                        ));
                    };
                    if !path.iter().any(|name| name == ancestor) {
                        return Err(AppError::invalid(format!(
                            "{ancestor} is not an ancestor of the column's population."
                        )));
                    }
                } else {
                    *of = None;
                }
            }
        }
    }
    Ok(record)
}

/// One table as the interface gets it.
#[derive(Debug, Clone, Serialize)]
pub struct TableRow {
    /// The table's id, which never changes.
    pub id: u64,
    /// The table.
    #[serde(flatten)]
    pub table: TableRecord,
    /// The header of each column, as FlowJo would write it, hidden ones
    /// included.
    pub headers: Vec<String>,
}

/// What a command that changes tables reports.
#[derive(Debug, Clone, Serialize)]
pub struct TableReport {
    /// False when there was nothing to do.
    pub done: bool,
    /// The step's label, as the Edit menu shows it.
    pub label: Option<String>,
    /// The ids of the tables the step created.
    pub ids: Vec<u64>,
    /// Every table after the step.
    pub tables: Vec<TableRow>,
    /// The workspace after the step.
    pub state: WorkspaceState,
}

/// The arguments of `tables.create`.
#[derive(Debug, Deserialize)]
pub struct CreateTable {
    /// The table's name. Without one it is named "Table" and a number.
    #[serde(default)]
    pub name: Option<String>,
    /// Its columns, if it starts with some.
    #[serde(default)]
    pub columns: Vec<ColumnRecord>,
    /// How its samples are put together, for one row per condition.
    #[serde(default)]
    pub conditions: Option<Conditions>,
}

/// The arguments of `tables.update`.
#[derive(Debug, Deserialize)]
pub struct UpdateTable {
    /// The table to change.
    pub id: u64,
    /// The whole table as it should be.
    pub table: TableRecord,
    /// What the step is called in the Edit menu, such as "Add column".
    #[serde(default)]
    pub label: Option<String>,
}

/// The arguments of `tables.remove`.
#[derive(Debug, Deserialize)]
pub struct TableArgs {
    /// The table.
    pub id: u64,
}

/// The arguments of `tables.preview` and `tables.export`.
#[derive(Debug, Deserialize)]
pub struct RunTable {
    /// The table.
    pub id: u64,
    /// The group whose samples are the rows. Without one, every sample of
    /// the workspace, in the order of the sample list.
    #[serde(default)]
    pub group: Option<u64>,
    /// The samples that are the rows, in this order. Not with a group.
    #[serde(default)]
    pub samples: Option<Vec<u64>>,
    /// Where to write the export: a path ending in `.xlsx` or `.csv`.
    #[serde(default)]
    pub path: Option<PathBuf>,
    /// Whether the table ends with FlowJo's Mean and SD rows. On by
    /// default, as in FlowJo.
    #[serde(default)]
    pub summary_rows: Option<bool>,
    /// The export's layout: FlowJo's (the default), or `tableau`, a long
    /// table for a Tableau data connection (see [`flowgo_table::LongSink`]).
    #[serde(default)]
    pub layout: Option<String>,
    /// Whether an Excel export has a second sheet, `Math`, with the formula,
    /// inputs and steps of every calculated number. Off by default.
    #[serde(default)]
    pub math: bool,
}

/// One row of a preview.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PreviewRow {
    /// The sample, for a sample's row; nothing for Mean and SD.
    pub sample: Option<u64>,
    /// The row's label: the sample's name, `Mean` or `SD`.
    pub label: String,
    /// One cell per visible column, as the export writes it. Empty where
    /// the sample has nothing for the column.
    pub cells: Vec<String>,
    /// What the row's wells hold, for a table by condition.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub holds: Option<Vec<Option<String>>>,
    /// The cells that rest on cells off the instrument's scale.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<CellMark>,
}

/// What `tables.preview` answers.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TablePreview {
    /// The visible columns' headers.
    pub headers: Vec<String>,
    /// The rows: samples first, then Mean and SD.
    pub rows: Vec<PreviewRow>,
    /// How many samples the table covers.
    pub samples: usize,
    /// True when the preview stops short of every sample.
    pub cut: bool,
    /// Why cells are empty, one line each.
    pub problems: Vec<String>,
    /// What each header's column holds, for a table by condition.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub places: Vec<Place>,
    /// What the marks of its cells mean, when it has some.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub off_scale: Option<String>,
}

/// How far the values of a row rest on cells off scale, one per column.
pub(crate) type Shares = Vec<Option<OffScaleShare>>;

/// The rows of a table, computed before they are written: each sample's
/// name, its values, and how far they rest on cells off scale.
pub(crate) struct Computed {
    pub(crate) rows: Vec<(String, Vec<Value>)>,
    shares: Vec<Shares>,
}

impl Computed {
    /// The columns to put beside those of a file, where some sample has
    /// something worth saying. `columns` are the table's.
    pub(crate) fn beside(&self, columns: &[&ColumnRecord]) -> Vec<(usize, String, Vec<Cell>)> {
        let visible = columns.iter().enumerate().filter(|(_, column)| !column.hidden);
        visible
            .enumerate()
            .flat_map(|(cell, (at, column))| {
                let shares: Shares = self.shares.iter().map(|row| row[at]).collect();
                // After the column, whose own place follows the sample's name.
                beside(cell + 2, &column.definition().label(), &shares)
            })
            .collect()
    }

    /// The two fields of a long table, one cell per sample and measure.
    fn fields(&self, columns: &[&ColumnRecord], before: usize) -> Vec<(usize, String, Vec<Cell>)> {
        let measures: Vec<usize> = (0..columns.len())
            .filter(|at| !columns[*at].hidden && !matches!(columns[*at].value, ColumnSpec::Keyword { .. }))
            .collect();
        let each = || {
            self.shares
                .iter()
                .flat_map(|row| measures.iter().map(|at| row[*at]))
        };
        vec![
            (
                before,
                SHARE_HEADER.to_owned(),
                each().map(|share| share_cell(share.as_ref())).collect(),
            ),
            (
                before,
                LIMIT_HEADER.to_owned(),
                each()
                    .map(|share| limit_cell(share.and_then(|share| share.limit)))
                    .collect(),
            ),
        ]
    }
}

/// What `tables.export` answers.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TableExported {
    /// The file written.
    pub path: PathBuf,
    /// Rows written: samples, or conditions for a table by condition.
    pub rows: u64,
    /// Columns written, besides the row labels and what goes beside a column
    /// about cells off scale.
    pub columns: usize,
    /// Why cells are empty, one line each.
    pub problems: Vec<String>,
}

/// Every table of the workspace by id.
pub(crate) fn stored(open: &Open) -> Result<BTreeMap<u64, TableRecord>, AppError> {
    let mut tables = BTreeMap::new();
    let mut bad = None;
    open.file.for_each(TABLE_KIND, |id, bytes| {
        match (id.parse::<u64>(), serde_json::from_slice::<TableRecord>(bytes)) {
            (Ok(id), Ok(record)) => {
                tables.insert(id, record);
            }
            _ => bad = Some(id.to_owned()),
        }
    })?;
    match bad {
        Some(id) => Err(AppError::new(
            "damaged",
            format!("The workspace holds a table {id} that this FlowGo cannot read."),
        )),
        None => Ok(tables),
    }
}

fn rows(open: &Open) -> Result<Vec<TableRow>, AppError> {
    Ok(stored(open)?
        .into_iter()
        .map(|(id, table)| TableRow {
            id,
            headers: table.columns.iter().map(|c| c.definition().label()).collect(),
            table,
        })
        .collect())
}

/// Stores a table under an id, as part of a step.
pub(crate) fn put(edit: &mut Edit<'_>, id: u64, record: &TableRecord) -> Result<(), CommandError> {
    edit.put(TABLE_KIND, &id.to_string(), &serde_json::to_vec(record)?)?;
    Ok(())
}

fn no_table(id: u64) -> AppError {
    AppError::not_found(format!("The workspace has no table {id}."))
}

fn table_report(open: &Open, step: Option<Step>) -> Result<TableReport, AppError> {
    let mut ids: Vec<u64> = step
        .iter()
        .flat_map(|step| &step.changes)
        .filter(|c| c.kind == TABLE_KIND && c.effect == Effect::Created)
        .filter_map(|c| c.id.parse().ok())
        .collect();
    ids.sort_unstable();
    Ok(TableReport {
        done: step.is_some(),
        label: step.map(|s| s.label),
        ids,
        tables: rows(open)?,
        state: open.state()?,
    })
}

pub(crate) fn table_error(error: TableError) -> AppError {
    AppError::new("io", format!("The table could not be written: {error}."))
}

/// Where an export goes and in which format.
#[derive(PartialEq)]
pub(crate) enum Format {
    Xlsx,
    Csv,
}

fn format_of(path: &Path) -> Result<Format, AppError> {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("xlsx") => Ok(Format::Xlsx),
        Some("csv") => Ok(Format::Csv),
        _ => Err(AppError::invalid(
            "A table is exported to a file ending in .xlsx or .csv.",
        )),
    }
}

/// Keeps the first problems and counts the rest.
#[derive(Default)]
pub(crate) struct Problems {
    lines: Vec<String>,
    more: usize,
}

impl Problems {
    pub(crate) fn add(&mut self, line: String) {
        if self.lines.contains(&line) {
            return;
        }
        if self.lines.len() < MAX_PROBLEMS {
            self.lines.push(line);
        } else {
            self.more += 1;
        }
    }

    pub(crate) fn finish(mut self) -> Vec<String> {
        if self.more > 0 {
            self.lines.push(format!("and {} more", self.more));
        }
        self.lines
    }
}

impl ColumnRecord {
    /// What a statistic column asks of a sample, or why the sample has
    /// nothing for it, as a sentence. `None` for any other column.
    pub(crate) fn request(&self, sample: &Sampled) -> Result<Option<StatSpec>, String> {
        let ColumnSpec::Statistic {
            path,
            stat,
            parameter,
            percentile,
            of,
        } = &self.value
        else {
            return Ok(None);
        };
        let name = &sample.record.name;
        let population = population_at(sample, path)
            .ok_or_else(|| format!("{name} has no population {}.", path.join(" / ")))?;
        // Checked here, so that a gate the sample cannot use empties its own
        // columns and not the whole row.
        sample.shown(population).map_err(|error| error.message)?;
        // FlowJo names a parameter "FL1-A :: CD3", its short name and its
        // label.
        let position = |short: &String| {
            sample
                .position(short)
                .or_else(|| sample.position(short.split(" :: ").next().unwrap_or(short)))
                .ok_or_else(|| format!("{name} has no parameter {short}."))
        };
        let parameter = parameter.as_ref().map(position).transpose()?;
        let ancestor = |ancestor: &String| {
            path.iter()
                .rposition(|n| n == ancestor)
                .and_then(|at| population_at(sample, &path[..=at]).flatten())
                .ok_or_else(|| format!("{name} has no ancestor {ancestor} of {}.", path.join(" / ")))
        };
        let of = of.as_ref().map(ancestor).transpose()?;
        Ok(Some(StatSpec {
            population,
            stat: stat.clone(),
            parameter,
            percentile: *percentile,
            of,
        }))
    }
}

/// A population's id in a sample, by its path of names.
pub(crate) fn population_at(sample: &Sampled, path: &[String]) -> Option<Option<u64>> {
    let mut population = None;
    for name in path {
        let (id, _) = sample
            .def
            .as_ref()?
            .populations()
            .find(|(_, stored)| stored.parent.map(|p| p.0) == population && &stored.name == name)?;
        population = Some(id.0);
    }
    Some(population)
}

/// A keyword of a sample: the workspace's edit, the sample list's copy, or
/// the file's own, by name in any case.
fn keyword_of(
    sample: &Sampled,
    name: &str,
    file: &mut Option<Option<FcsFile<std::fs::File>>>,
) -> Option<String> {
    let record = &sample.record;
    if let Some((_, value)) = record.edit_of(name) {
        return Some(value.to_owned());
    }
    if let Some(value) = record.value(&name.to_uppercase()) {
        return Some(value.to_owned());
    }
    let file = file
        .get_or_insert_with(|| FcsFile::open(&record.path).ok())
        .as_ref()?;
    let key = file
        .keywords()
        .iter()
        .find(|keyword| keyword.key.eq_ignore_ascii_case(name))?
        .key;
    file.keyword(key).ok().flatten().map(|value| value.into_owned())
}

impl Session {
    /// The workspace's tables, in the order they were made.
    pub fn tables(&self) -> Result<Vec<TableRow>, AppError> {
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        rows(open)
    }

    /// Makes a table, as one step of undo.
    pub fn create_table(&self, arguments: CreateTable) -> Result<TableReport, AppError> {
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let existing = stored(open)?;
        let name = match arguments.name.filter(|name| !name.trim().is_empty()) {
            Some(name) => name,
            None => (existing.len() + 1..)
                .map(|number| format!("Table {number}"))
                .find(|name| existing.values().all(|table| table.name != *name))
                .unwrap_or_else(|| "Table".to_owned()),
        };
        let record = checked(TableRecord {
            v: 1,
            name,
            columns: arguments.columns,
            conditions: arguments.conditions,
        })?;
        let label = format!("Create table {}", record.name);
        let step = run(open, |file| {
            file.edit("table.create", &label, |edit| {
                let id = edit.new_id();
                put(edit, id, &record)
            })
        })?;
        table_report(open, step)
    }

    /// Stores a table again as the interface sends it, as one step of undo.
    pub fn update_table(&self, arguments: UpdateTable) -> Result<TableReport, AppError> {
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let id = arguments.id;
        let before = stored(open)?.remove(&id).ok_or_else(|| no_table(id))?;
        let record = checked(arguments.table)?;
        if record == before {
            return table_report(open, None);
        }
        let label = arguments
            .label
            .map(|label| label.trim().chars().take(80).collect::<String>())
            .filter(|label| !label.is_empty())
            .unwrap_or_else(|| format!("Change table {}", record.name));
        let step = run(open, |file| {
            file.edit("table.update", &label, |edit| put(edit, id, &record))
        })?;
        table_report(open, step)
    }

    /// Removes a table, as one step of undo.
    pub fn remove_table(&self, arguments: &TableArgs) -> Result<TableReport, AppError> {
        let mut guard = self.lock();
        let open = guard.as_mut().ok_or_else(AppError::no_workspace)?;
        let id = arguments.id;
        let record = stored(open)?.remove(&id).ok_or_else(|| no_table(id))?;
        let label = format!("Remove table {}", record.name);
        let step = run(open, |file| {
            file.edit("table.remove", &label, |edit| {
                edit.delete(TABLE_KIND, &id.to_string())?;
                Ok(())
            })
        })?;
        table_report(open, step)
    }

    /// The table and the samples that are its rows.
    pub(crate) fn table_and_samples(
        &self,
        arguments: &RunTable,
    ) -> Result<(TableRecord, Vec<u64>), AppError> {
        let table = {
            let guard = self.lock();
            let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
            stored(open)?
                .remove(&arguments.id)
                .ok_or_else(|| no_table(arguments.id))?
        };
        let samples = match (arguments.group, &arguments.samples) {
            (Some(_), Some(_)) => {
                return Err(AppError::invalid(
                    "A table's rows are a group or a list of samples, not both.",
                ));
            }
            (None, Some(samples)) => samples.clone(),
            (Some(group), None) => {
                self.groups()?
                    .into_iter()
                    .find(|row| row.id == group)
                    .ok_or_else(|| AppError::not_found(format!("The workspace has no group {group}.")))?
                    .members
            }
            (None, None) => self.samples()?.into_iter().map(|row| row.id).collect(),
        };
        Ok((table, samples))
    }

    /// One sample's row: its name, one value per column given, and how far
    /// each rests on cells off scale. Formula
    /// columns are left empty for the table engine to compute, and so are
    /// hidden columns unless `hidden` says a formula may read them.
    pub(crate) fn table_row(
        &self,
        id: u64,
        columns: &[&ColumnRecord],
        hidden: bool,
        problems: &mut Problems,
    ) -> (String, Vec<Value>, Shares) {
        let mut values = vec![Value::Missing; columns.len()];
        let mut shares: Shares = vec![None; columns.len()];
        let sample = match self.sampled(id) {
            Ok(sample) => sample,
            Err(error) => {
                problems.add(format!("Sample {id}: {}", error.message));
                return (format!("Sample {id}"), values, shares);
            }
        };
        let name = sample.record.name.clone();
        let mut requests = Vec::new();
        let mut places = Vec::new();
        let mut file = None;
        for (at, column) in columns.iter().enumerate() {
            if column.hidden && !hidden {
                continue;
            }
            match &column.value {
                ColumnSpec::Formula { .. } => {}
                ColumnSpec::Keyword { name: keyword } => {
                    if let Some(value) = keyword_of(&sample, keyword, &mut file) {
                        values[at] = Value::Text(value);
                    }
                }
                ColumnSpec::Statistic { .. } => match column.request(&sample) {
                    Ok(Some(request)) => {
                        requests.push(request);
                        places.push(at);
                    }
                    Ok(None) => {}
                    Err(problem) => problems.add(problem),
                },
            }
        }
        if !requests.is_empty() {
            match self.statistics_of(&sample, &requests) {
                Ok((found, rest)) => {
                    for ((at, value), share) in places.into_iter().zip(found).zip(rest) {
                        if let Some(value) = value {
                            values[at] = Value::Number(value);
                            shares[at] = share;
                        }
                    }
                }
                Err(error) => problems.add(format!("{name}: {}", error.message)),
            }
        }
        (name, values, shares)
    }

    /// The table and the samples whose rows a preview shows.
    pub(crate) fn preview_rows(&self, arguments: &RunTable) -> Result<(TableRecord, Vec<u64>), AppError> {
        let (table, mut samples) = self.table_and_samples(arguments)?;
        samples.truncate(PREVIEW_ROWS);
        Ok((table, samples))
    }

    /// The names of these samples and their values for every column, hidden
    /// ones included and formulas left empty: what a table's formulas are
    /// computed from.
    pub(crate) fn full_rows(&self, table: &TableRecord, samples: &[u64]) -> (Vec<String>, Vec<Vec<Value>>) {
        let columns: Vec<&ColumnRecord> = table.columns.iter().collect();
        let mut problems = Problems::default();
        samples
            .iter()
            .map(|id| {
                let (name, values, _) = self.table_row(*id, &columns, true, &mut problems);
                (name, values)
            })
            .unzip()
    }

    /// Computes a table over a group's samples, for the editor's preview.
    pub fn preview_table(&self, arguments: &RunTable) -> Result<TablePreview, AppError> {
        let (table, samples) = self.table_and_samples(arguments)?;
        if table.conditions.is_some() {
            return self.preview_conditions(&table, &samples);
        }
        let definition = table.definition();
        let options = TableOptions {
            summary_rows: arguments.summary_rows.unwrap_or(true),
            ..TableOptions::default()
        };
        let columns: Vec<&ColumnRecord> = table.columns.iter().collect();
        let mut problems = Problems::default();
        let hidden = formula_problems(&definition, &mut problems);
        let mut run = TableRun::start(&definition, options, MemoryTable::default()).map_err(table_error)?;
        let shown = samples.len().min(PREVIEW_ROWS);
        let mut marks: Vec<Vec<CellMark>> = Vec::with_capacity(shown);
        for &id in &samples[..shown] {
            let (name, values, shares) = self.table_row(id, &columns, hidden, &mut problems);
            run.add_full_row(&name, values).map_err(table_error)?;
            let visible = shares.iter().zip(&columns).filter(|(_, column)| !column.hidden);
            let marked = visible.enumerate().filter_map(|(cell, (share, _))| {
                let share = share.as_ref().filter(|share| share.worth_saying())?;
                Some(CellMark {
                    cell,
                    percent: Some(share.percent),
                    limit: share.limit,
                    why: share.sentence(),
                })
            });
            marks.push(marked.collect());
        }
        let note = explain_marks(marks.iter().flatten());
        let memory = run.finish().map_err(table_error)?;
        let text = |cell: &Cell| match cell {
            Cell::Empty => String::new(),
            Cell::Text(text) | Cell::Number { text, .. } => text.clone(),
        };
        let mut all = memory.rows.into_iter();
        let headers = all
            .next()
            .map(|header| header.iter().skip(1).map(text).collect())
            .unwrap_or_default();
        let mut marks = marks.into_iter();
        let rows = all
            .enumerate()
            .map(|(at, row)| PreviewRow {
                sample: samples[..shown].get(at).copied(),
                label: row.first().map(text).unwrap_or_default(),
                cells: row.iter().skip(1).map(text).collect(),
                holds: None,
                marks: marks.next().unwrap_or_default(),
            })
            .collect();
        Ok(TablePreview {
            headers,
            rows,
            samples: samples.len(),
            cut: shown < samples.len(),
            problems: problems.finish(),
            places: Vec::new(),
            off_scale: note,
        })
    }

    /// Computes the rows of a table.
    pub(crate) fn computed(
        &self,
        samples: &[u64],
        columns: &[&ColumnRecord],
        hidden: bool,
        problems: &mut Problems,
    ) -> Computed {
        let rows = samples
            .iter()
            .map(|id| self.table_row(*id, columns, hidden, problems));
        let (rows, shares) = rows
            .map(|(name, values, shares)| ((name, values), shares))
            .unzip();
        Computed { rows, shares }
    }

    /// Writes a table over a group's samples to an Excel or CSV file.
    pub fn export_table(&self, arguments: &RunTable) -> Result<TableExported, AppError> {
        let path = arguments
            .path
            .clone()
            .ok_or_else(|| AppError::invalid("An export needs a path to write to."))?;
        let format = format_of(&path)?;
        let (table, samples) = self.table_and_samples(arguments)?;
        let columns: Vec<&ColumnRecord> = table.columns.iter().collect();
        let visible = columns.iter().filter(|c| !c.hidden).count();
        if visible == 0 {
            return Err(AppError::invalid(format!(
                "The table {} has no columns to export.",
                table.name
            )));
        }
        let mut definition = table.definition();
        let tableau = match arguments.layout.as_deref() {
            None | Some("flowjo") => false,
            Some("tableau") => true,
            Some(other) => {
                return Err(AppError::invalid(format!(
                    "A table is exported in the layout flowjo or tableau, not {other}."
                )));
            }
        };
        if arguments.math && (tableau || format == Format::Csv) {
            return Err(AppError::invalid(
                "The math is a second sheet of an Excel file in FlowJo's layout, so it needs a path ending in .xlsx.",
            ));
        }
        if table.conditions.is_some() {
            let mut problems = Problems::default();
            let (rows, columns) =
                self.export_conditions(&path, &format, &table, &samples, arguments, &mut problems)?;
            return Ok(TableExported {
                path,
                rows,
                columns,
                problems: problems.finish(),
            });
        }
        if tableau {
            return self.export_tableau(&path, format, &mut definition, &table, &samples, visible);
        }
        let options = TableOptions {
            summary_rows: arguments.summary_rows.unwrap_or(true),
            ..TableOptions::default()
        };
        let mut problems = Problems::default();
        let rows = match format {
            Format::Xlsx if arguments.math => {
                self.export_with_math(&path, &table, &samples, options, arguments, &mut problems)?
            }
            Format::Xlsx => {
                let sink = XlsxFile::create(&path).map_err(table_error)?;
                self.write_table(&definition, options, sink, &samples, &columns, &mut problems)?
            }
            Format::Csv => {
                let sink = CsvFile::create(&path).map_err(table_error)?;
                self.write_table(&definition, options, sink, &samples, &columns, &mut problems)?
            }
        };
        Ok(TableExported {
            path,
            rows,
            columns: visible,
            problems: problems.finish(),
        })
    }

    /// Writes a table in the long layout Tableau reads: one row per sample
    /// and statistic, full precision, no Mean and SD rows, with the
    /// sample's well and its place on the plate as attributes.
    fn export_tableau(
        &self,
        path: &Path,
        format: Format,
        definition: &mut TableDefinition,
        table: &TableRecord,
        samples: &[u64],
        visible: usize,
    ) -> Result<TableExported, AppError> {
        let plate: [(&str, &str); 3] = [
            ("Well", "FLOWGO WELL"),
            ("Plate Row", "FLOWGO PLATE ROW"),
            ("Plate Column", "FLOWGO PLATE COLUMN"),
        ];
        for (at, (header, keyword)) in plate.iter().enumerate() {
            definition.columns.insert(
                at,
                ColumnDefinition {
                    value: ColumnValue::Keyword((*keyword).into()),
                    rename: Some((*header).into()),
                    hidden: false,
                },
            );
        }
        let options = TableOptions {
            numbers: NumberStyle::Full,
            summary_rows: false,
        };
        let columns: Vec<&ColumnRecord> = table.columns.iter().collect();
        let mut problems = Problems::default();
        let hidden = formula_problems(definition, &mut problems);
        let rows = match format {
            Format::Xlsx => {
                let sink = XlsxFile::create(path).map_err(table_error)?;
                self.write_tableau(
                    definition,
                    options,
                    sink,
                    samples,
                    &columns,
                    hidden,
                    &mut problems,
                )?
            }
            Format::Csv => {
                let sink = CsvFile::create(path).map_err(table_error)?;
                self.write_tableau(
                    definition,
                    options,
                    sink,
                    samples,
                    &columns,
                    hidden,
                    &mut problems,
                )?
            }
        };
        Ok(TableExported {
            path: path.to_path_buf(),
            rows,
            columns: visible + plate.len(),
            problems: problems.finish(),
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn write_tableau<K: TableSink>(
        &self,
        definition: &TableDefinition,
        options: TableOptions,
        sink: K,
        samples: &[u64],
        columns: &[&ColumnRecord],
        hidden: bool,
        problems: &mut Problems,
    ) -> Result<u64, AppError> {
        let computed = self.computed(samples, columns, hidden, problems);
        // The sample, its attributes, and the fields of every long table.
        let keywords = definition
            .visible()
            .filter(|column| matches!(column.value, ColumnValue::Keyword(_)));
        let fields = computed.fields(columns, 1 + keywords.count() + LONG_FIELDS.len());
        let sink = LongSink::new(definition, Beside::new(sink, fields));
        let mut run = TableRun::start(definition, options, sink).map_err(table_error)?;
        for (&id, (name, values)) in samples.iter().zip(computed.rows) {
            let well = self.sampled(id).ok().and_then(|sample| {
                sample
                    .record
                    .well()
                    .filter(|well| well_position(well).is_some())
                    .or_else(|| well_of_name(&sample.record.name))
                    .map(str::to_owned)
            });
            let place = well.as_deref().and_then(well_position);
            let mut row = vec![
                well.map_or(Value::Missing, Value::Text),
                place.map_or(Value::Missing, |(row, _)| {
                    Value::Text(char::from(b'A' + row as u8).to_string())
                }),
                place.map_or(Value::Missing, |(_, column)| Value::Number(f64::from(column + 1))),
            ];
            row.extend(values);
            run.add_full_row(&name, row).map_err(table_error)?;
        }
        Ok(run.finish().map_err(table_error)?.rows())
    }

    fn write_table<K: TableSink>(
        &self,
        definition: &TableDefinition,
        options: TableOptions,
        sink: K,
        samples: &[u64],
        columns: &[&ColumnRecord],
        problems: &mut Problems,
    ) -> Result<u64, AppError> {
        let hidden = formula_problems(definition, problems);
        let computed = self.computed(samples, columns, hidden, problems);
        let sink = Beside::new(sink, computed.beside(columns));
        let mut run = TableRun::start(definition, options, sink).map_err(table_error)?;
        for (name, values) in computed.rows {
            run.add_full_row(&name, values).map_err(table_error)?;
        }
        let rows = run.rows();
        run.finish().map_err(table_error)?;
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stat(path: &[&str], stat: &str, parameter: Option<&str>) -> ColumnRecord {
        ColumnRecord {
            value: ColumnSpec::Statistic {
                path: path.iter().map(|s| (*s).to_owned()).collect(),
                stat: stat.to_owned(),
                parameter: parameter.map(str::to_owned),
                percentile: None,
                of: None,
            },
            rename: None,
            hidden: false,
        }
    }

    #[test]
    fn headers_are_flowjo_s() {
        let table = TableRecord {
            v: 1,
            name: "T".into(),
            columns: vec![
                stat(&["Cells", "Live"], "freq_parent", None),
                stat(&["Cells"], "median", Some("FL1-A")),
                ColumnRecord {
                    value: ColumnSpec::Keyword {
                        name: "$WELLID".into(),
                    },
                    rename: Some("Well".into()),
                    hidden: false,
                },
            ],
            conditions: None,
        };
        let headers: Vec<String> = table
            .definition()
            .columns
            .iter()
            .map(ColumnDefinition::label)
            .collect();
        assert_eq!(
            headers,
            ["Cells/Live | Freq. of Parent", "Cells | Median (FL1-A)", "Well"]
        );
    }

    #[test]
    fn a_column_round_trips_through_the_engine_s_definition() {
        let column = stat(&["Cells", "Live"], "geometric_mean", Some("PE-A"));
        let back = ColumnRecord::from_definition(&column.definition());
        assert_eq!(back, column);
        let json = serde_json::to_string(&column).unwrap();
        assert_eq!(serde_json::from_str::<ColumnRecord>(&json).unwrap(), column);
    }

    #[test]
    fn checks_catch_what_cannot_be_computed() {
        let table = |columns| TableRecord {
            v: 0,
            name: " T ".into(),
            columns,
            conditions: None,
        };
        assert!(checked(table(vec![stat(&[], "median", None)])).is_err());
        assert!(checked(table(vec![stat(&[], "nonsense", None)])).is_err());
        let mut freq = stat(&["A", "B"], "freq_of", None);
        if let ColumnSpec::Statistic { of, .. } = &mut freq.value {
            *of = Some("C".into());
        }
        assert!(checked(table(vec![freq])).is_err());
        let ok = checked(table(vec![stat(&["A"], "count", Some("FL1-A"))])).unwrap();
        assert_eq!(ok.name, "T");
        assert_eq!(ok.columns[0], stat(&["A"], "count", None));
        assert!(format_of(Path::new("a.XLSX")).is_ok());
        assert!(format_of(Path::new("a.xls")).is_err());
    }
}
