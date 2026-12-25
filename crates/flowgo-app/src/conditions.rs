//! Results by condition: a table with one row for each combination of what
//! the wells hold, instead of one row per sample.
//!
//! What a well holds is a keyword of its sample, most often set by a plate
//! map ([`crate::platemap`]). A table with [`Conditions`] is first computed
//! as any other, one value per well and column. The wells that hold the
//! same are then one row: the mean of their values, the SD, how many wells
//! have a value, and, when asked for, the mean against that of a control.
//! A well's own values are used in full, not as a table would round them.
//!
//! The control's wells are those that hold the control's value in the
//! compared column and the same as the row in the columns `within`. Each
//! value can have a control of its own, as two antibodies of different
//! isotypes do.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use flowgo_table::{
    Cell, ColumnDefinition, ColumnValue, CsvFile, NumberStyle, SummaryWork, TableSink, Value, XlsxFile,
    explain_summary, formula, measure_cells, unique_headers, written,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::error::AppError;
use crate::math::{Math, MathInput, Open, arg, num, rounded, spread_steps, step};
use crate::math_export::MathSheet;
use crate::off_scale_results::{
    Beside, CellMark, LIMIT_HEADER, Limit, OffScaleShare, SHARE_HEADER, explain_marks, limit_cell, share_cell,
};
use crate::session::Session;
use crate::tables::{
    ColumnRecord, ColumnSpec, Format, PreviewRow, Problems, RunTable, Shares, TablePreview, TableRecord,
    formula_problems, population_at, table_error,
};

/// The most columns whose values make a condition.
const MAX_BY: usize = 10;
/// The longest name or value, in characters.
const MAX_CHARS: usize = 200;
/// The most conditions a preview shows.
const PREVIEW_CONDITIONS: usize = 2_000;
/// The most values of a keyword one cell lists.
const MAX_VALUES: usize = 12;

/// How a table's samples are put together into conditions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conditions {
    /// The keywords, such as `Cell line` and `Stain`, whose values make a
    /// condition. The rows are in the order of the first, then the second.
    pub by: Vec<String>,
    /// What each condition is compared with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compare: Option<Compare>,
}

/// The control each condition is compared with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Compare {
    /// The keyword, one of [`Conditions::by`], that tells a control from
    /// what it controls.
    pub column: String,
    /// The value of the control.
    pub control: String,
    /// The values with a control of their own, or with none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub controls: BTreeMap<String, Option<String>>,
    /// The keywords a control must have in common with what it controls.
    /// Without it, all the others of [`Conditions::by`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within: Option<Vec<String>>,
    /// The mean divided by the control's, or less the control's.
    #[serde(default, rename = "as")]
    pub how: How,
    /// Compares counts and percentages too. Left out otherwise: how many
    /// cells a well gave says little beside another's, and each would take
    /// up a column.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub counts: bool,
}

/// How a mean is set against its control's.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    /// The mean ÷ the control's.
    #[default]
    Ratio,
    /// The mean − the control's.
    Difference,
}

impl How {
    fn header(self) -> &'static str {
        match self {
            How::Ratio => "Ratio to control",
            How::Difference => "Difference from control",
        }
    }
}

/// What a column of the table by condition holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    /// What the wells hold.
    Condition,
    /// The control the row is compared with.
    Control,
    /// The values of a keyword column.
    Keyword,
    /// The mean of the wells.
    Mean,
    /// Their standard deviation.
    Sd,
    /// How many wells have a value.
    N,
    /// The mean against the control's.
    Compare,
}

/// One column of the table by condition.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Place {
    /// What it holds.
    pub part: Part,
    /// The table's column it is made from, counted over all of them, hidden
    /// ones included.
    pub column: Option<usize>,
}

/// The arguments of `math.condition`: one number of a table by condition.
#[derive(Debug, Deserialize)]
pub struct ConditionMathArgs {
    /// The table.
    pub id: u64,
    /// The group whose samples the table covers, as for the preview.
    #[serde(default)]
    pub group: Option<u64>,
    /// The samples it covers. Not with a group.
    #[serde(default)]
    pub samples: Option<Vec<u64>>,
    /// The table's column.
    pub column: usize,
    /// What of it: `mean`, `sd`, `n` or `compare`.
    pub part: Part,
    /// What the row's wells hold, one per [`Conditions::by`].
    pub values: Vec<Option<String>>,
    /// Asks for the control's wells of that row instead of its own.
    #[serde(default)]
    pub control: bool,
}

impl Conditions {
    /// The positions of the keywords a control has in common with its row.
    fn within(&self, compare: &Compare) -> Vec<usize> {
        let by = self.by.iter().enumerate();
        by.filter(|(_, name)| match &compare.within {
            Some(within) => within.contains(name),
            None => **name != compare.column,
        })
        .map(|(at, _)| at)
        .collect()
    }

    /// The keywords a control has in common with its row.
    pub(crate) fn shared_with_control(&self) -> Vec<String> {
        let compare = self.compare.as_ref();
        let within = compare.map_or_else(Vec::new, |compare| self.within(compare));
        within.into_iter().map(|at| self.by[at].clone()).collect()
    }

    /// The control of wells that hold this, and the control's wells by
    /// position. A control is compared with itself, unless it is given
    /// another.
    pub(crate) fn control_of(
        &self,
        wells: &[Well],
        holds: &[Option<String>],
    ) -> Option<(String, Vec<usize>)> {
        let compare = self.compare.as_ref()?;
        let at = self.by.iter().position(|by| *by == compare.column)?;
        let value = holds.get(at)?.as_ref()?;
        let control = match compare.controls.get(value) {
            Some(control) => control.as_ref()?,
            None if compare
                .controls
                .values()
                .flatten()
                .any(|control| control == value) =>
            {
                value
            }
            None => &compare.control,
        };
        let within = self.within(compare);
        let found = wells.iter().enumerate().filter(|(_, well)| {
            well.holds[at].as_ref() == Some(control) && within.iter().all(|at| well.holds[*at] == holds[*at])
        });
        Some((control.clone(), found.map(|(at, _)| at).collect()))
    }
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Conditions ready to store: names trimmed, and checked. None when there
/// is no keyword to go by.
pub(crate) fn checked(conditions: Option<Conditions>) -> Result<Option<Conditions>, AppError> {
    let Some(mut conditions) = conditions else {
        return Ok(None);
    };
    let bad = |text: &str| text.is_empty() || text.chars().count() > MAX_CHARS;
    for name in &mut conditions.by {
        *name = name.trim().to_owned();
        if bad(name) {
            return Err(AppError::invalid(
                "A condition goes by keywords with names of 1 to 200 characters.",
            ));
        }
    }
    if conditions.by.is_empty() {
        return Ok(None);
    }
    if conditions.by.len() > MAX_BY {
        return Err(AppError::invalid(format!(
            "A condition goes by at most {MAX_BY} keywords."
        )));
    }
    for (at, name) in conditions.by.iter().enumerate() {
        if conditions.by[..at].iter().any(|other| same(other, name)) {
            return Err(AppError::invalid(format!("The rows go by {name} twice.")));
        }
    }
    if let Some(compare) = &mut conditions.compare {
        compare.control = compare.control.trim().to_owned();
        if bad(&compare.control) {
            return Err(AppError::invalid(
                "A comparison needs the value that marks the control.",
            ));
        }
        let known = |name: &str| {
            let name = name.trim();
            conditions
                .by
                .iter()
                .find(|by| same(by, name))
                .cloned()
                .ok_or_else(|| {
                    AppError::invalid(format!(
                        "The rows do not go by {name}, so it cannot be used to find a control."
                    ))
                })
        };
        compare.column = known(&compare.column)?;
        if let Some(within) = &mut compare.within {
            for name in within.iter_mut() {
                *name = known(name)?;
            }
            if within.contains(&compare.column) {
                return Err(AppError::invalid(format!(
                    "A control differs in {}, so it cannot be looked for within the same one.",
                    compare.column
                )));
            }
        }
        let controls = std::mem::take(&mut compare.controls);
        for (value, control) in controls {
            let value = value.trim().to_owned();
            let control = control.map(|control| control.trim().to_owned());
            if bad(&value) || control.as_deref().is_some_and(bad) {
                return Err(AppError::invalid(
                    "A value and its control have 1 to 200 characters.",
                ));
            }
            compare.controls.insert(value, control);
        }
    }
    Ok(Some(conditions))
}

/// One well: a sample that holds something.
pub(crate) struct Well {
    pub(crate) sample: u64,
    pub(crate) name: String,
    /// What it holds, one per keyword of the conditions.
    pub(crate) holds: Vec<Option<String>>,
    /// Its value for each column of the table. Empty until they are asked for.
    values: Vec<Value>,
    /// How far each value rests on cells off scale.
    shares: Shares,
}

/// One row: the wells that hold the same.
struct Condition {
    holds: Vec<Option<String>>,
    /// Its wells, by position.
    wells: Vec<usize>,
    /// The control's value and its wells, when it is compared with one.
    control: Option<(String, Vec<usize>)>,
}

impl Condition {
    fn label(&self) -> String {
        label(&self.holds)
    }
}

/// What a condition is called: the values of its wells.
pub(crate) fn label(holds: &[Option<String>]) -> String {
    let held: Vec<&str> = holds.iter().flatten().map(String::as_str).collect();
    held.join(" · ")
}

/// Why a condition has no ratio to its control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum RatioGap {
    /// The control's mean is zero or below.
    Control,
    /// The condition's own mean is below zero.
    Mean,
}

impl RatioGap {
    /// What is not as a ratio needs it, for one condition.
    fn because(self) -> &'static str {
        match self {
            RatioGap::Control => "the control's mean is not above zero",
            RatioGap::Mean => "the condition's own mean is below zero",
        }
    }
}

/// A mean against its control's, or why there is none.
fn against(how: How, mean: f64, control: f64) -> Result<f64, RatioGap> {
    match how {
        How::Difference => Ok(mean - control),
        How::Ratio if control > 0.0 && mean >= 0.0 => Ok(mean / control),
        How::Ratio if control > 0.0 => Err(RatioGap::Mean),
        How::Ratio => Err(RatioGap::Control),
    }
}

/// How a comparison is written: a ratio is a plain number, and a difference
/// of percentages is one of percentage points.
fn compared(value: f64, how: How, column: &ColumnDefinition, style: NumberStyle) -> Cell {
    let percent =
        matches!(&column.value, ColumnValue::Statistic { statistic, .. } if statistic.is_frequency());
    let plain = ColumnDefinition::formula("");
    let as_column = if how == How::Difference && percent {
        column
    } else {
        &plain
    };
    written(value, as_column, style).0
}

/// The conditions without a ratio although both means are there, by column
/// and reason.
type NoRatio = BTreeMap<(usize, RatioGap), Vec<String>>;

/// Some of these names, and how many more there are.
pub(crate) fn some_of(names: &[String]) -> String {
    let shown = names.iter().take(3).cloned().collect::<Vec<_>>().join("; ");
    match names.len().saturating_sub(3) {
        0 => shown,
        more => format!("{shown}; and {more} more"),
    }
}

/// A table's wells put together into conditions.
struct Results<'t> {
    table: &'t TableRecord,
    conditions: &'t Conditions,
    columns: Vec<ColumnDefinition>,
    wells: Vec<Well>,
    rows: Vec<Condition>,
}

/// The order of the values of one keyword: numbers by size, and any others
/// as the samples have them.
pub(crate) fn levels(values: impl Iterator<Item = Option<String>>) -> Vec<Option<String>> {
    let mut levels: Vec<Option<String>> = Vec::new();
    for value in values {
        if !levels.contains(&value) {
            levels.push(value);
        }
    }
    let number = |value: &Option<String>| value.as_ref().and_then(|text| text.parse::<f64>().ok());
    if levels.iter().flatten().all(|text| text.parse::<f64>().is_ok()) {
        levels.sort_by(|a, b| {
            number(a)
                .partial_cmp(&number(b))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    }
    // Wells without a value go last.
    levels.sort_by_key(Option::is_none);
    levels
}

impl<'t> Results<'t> {
    fn new(table: &'t TableRecord, conditions: &'t Conditions, wells: Vec<Well>) -> Results<'t> {
        let order: Vec<Vec<Option<String>>> = (0..conditions.by.len())
            .map(|at| levels(wells.iter().map(|well| well.holds[at].clone())))
            .collect();
        let mut rows: BTreeMap<Vec<usize>, Vec<usize>> = BTreeMap::new();
        for (at, well) in wells.iter().enumerate() {
            let place = well.holds.iter().zip(&order).map(|(value, levels)| {
                levels
                    .iter()
                    .position(|level| level == value)
                    .unwrap_or(levels.len())
            });
            rows.entry(place.collect()).or_default().push(at);
        }
        let mut results = Results {
            table,
            conditions,
            columns: table.columns.iter().map(ColumnRecord::definition).collect(),
            rows: Vec::new(),
            wells,
        };
        results.rows = rows
            .into_values()
            .map(|wells| {
                let holds = results.wells[wells[0]].holds.clone();
                Condition {
                    control: results.control_of(&holds),
                    holds,
                    wells,
                }
            })
            .collect();
        results
    }

    fn control_of(&self, holds: &[Option<String>]) -> Option<(String, Vec<usize>)> {
        self.conditions.control_of(&self.wells, holds)
    }

    /// The numbers of these wells in a column, in full.
    fn numbers(&self, wells: &[usize], column: usize) -> Vec<f64> {
        let values = wells.iter().filter_map(|at| self.wells[*at].values.get(column));
        values
            .filter_map(|value| match value {
                Value::Number(value) => written(*value, &self.columns[column], NumberStyle::Full).1,
                _ => None,
            })
            .collect()
    }

    /// How far the mean of these wells rests on cells off scale: the mean of
    /// their shares, and which way it can be off. Nothing when no well has
    /// anything worth saying.
    fn off_scale(&self, wells: &[usize], column: usize) -> Option<OffScaleShare> {
        let shares = self.shares(wells, column)?;
        self.worth_saying(wells, column).then_some(shares)
    }

    fn worth_saying(&self, wells: &[usize], column: usize) -> bool {
        let shares = wells.iter().filter_map(|at| self.wells[*at].shares.get(column));
        shares.flatten().any(OffScaleShare::worth_saying)
    }

    fn shares(&self, wells: &[usize], column: usize) -> Option<OffScaleShare> {
        let shares = wells.iter().filter_map(|at| self.wells[*at].shares.get(column));
        let shares: Vec<&OffScaleShare> = shares.flatten().collect();
        let sum: f64 = shares.iter().map(|share| share.percent).sum();
        (!shares.is_empty()).then(|| OffScaleShare {
            percent: sum / shares.len() as f64,
            limit: shares
                .iter()
                .fold(None, |all, share| Limit::both(all, share.limit)),
        })
    }

    /// Which way the comparison of a row with its control can be off.
    fn compared_limit(&self, row: &Condition, column: usize) -> Option<Limit> {
        // A control against itself is 1, or 0, whatever its cells read.
        let (_, control) = row.control.as_ref().filter(|(_, wells)| *wells != row.wells)?;
        let style = NumberStyle::Full;
        let (mean, _) = self.spread(&row.wells, column, style).mean?;
        let (base, _) = self.spread(control, column, style).mean?;
        against(self.how(), mean, base).ok()?;
        let limit = |wells: &[usize]| self.off_scale(wells, column).and_then(|share| share.limit);
        // The higher the control, the lower the comparison.
        Limit::both(limit(&row.wells), limit(control).map(Limit::turned))
    }

    /// What to know of a mean that rests on cells off scale.
    fn mean_says(&self, wells: &[usize], column: usize, share: &OffScaleShare) -> String {
        let limited = wells
            .iter()
            .filter_map(|at| self.wells[*at].shares.get(column).copied().flatten())
            .filter(|share| share.limit.is_some())
            .count();
        let of_wells = if wells.len() > 1 {
            ", on average over the wells,"
        } else {
            ""
        };
        let start = format!(
            "{:.0}% of the cells{of_wells} are off the instrument's scale",
            share.percent
        );
        let Some(limit) = share.limit else {
            return format!("{start}. The value holds as long as those cells belong in the population.");
        };
        let which = match limited {
            1 if wells.len() == 1 => String::new(),
            1 => " in 1 well".to_owned(),
            wells => format!(" in {wells} wells"),
        };
        match limit {
            Limit::AtLeast => {
                format!(
                    "{start} and read too low. They decide the value{which}, so the true value is this or higher."
                )
            }
            Limit::AtMost => format!("{start}{which}, so the true value is this or lower."),
            Limit::Unsure => format!("{start}. They decide the value{which}, so it can be off either way."),
        }
    }

    /// What to know of a comparison whose means rest on cells off scale.
    fn compare_says(&self, row: &Condition, column: usize, limit: Limit) -> String {
        let limited = |wells: &[usize]| self.off_scale(wells, column).is_some_and(|s| s.limit.is_some());
        let control = row.control.as_ref().is_some_and(|(_, wells)| limited(wells));
        let whose = match (limited(&row.wells), control) {
            (true, true) => "The mean and its control's both rest",
            (false, true) => "The control's mean rests",
            _ => "The mean rests",
        };
        let so = match limit {
            Limit::AtLeast => "is this or higher",
            Limit::AtMost => "is this or lower",
            Limit::Unsure => "can be off either way",
        };
        format!("{whose} on cells off the instrument's scale, so the true value {so}.")
    }

    /// The cells of a row that rest on cells off scale.
    fn marks(&self, row: &Condition, places: &[Place]) -> Vec<CellMark> {
        let mark = |(cell, place): (usize, &Place)| match (place.part, place.column?) {
            (Part::Mean, column) => {
                let share = self.off_scale(&row.wells, column)?;
                Some(CellMark {
                    cell,
                    percent: Some(share.percent),
                    limit: share.limit,
                    why: self.mean_says(&row.wells, column, &share),
                })
            }
            (Part::Compare, column) => {
                let limit = self.compared_limit(row, column)?;
                Some(CellMark {
                    cell,
                    percent: None,
                    limit: Some(limit),
                    why: self.compare_says(row, column, limit),
                })
            }
            _ => None,
        };
        places.iter().enumerate().filter_map(mark).collect()
    }

    /// The columns of a file beside those that rest on cells off scale.
    fn beside(&self, places: &[Place]) -> Vec<(usize, String, Vec<Cell>)> {
        let mut columns = Vec::new();
        for (at, place) in places.iter().enumerate() {
            let Some(column) = place.column else { continue };
            let label = self.columns[column].label();
            if place.part == Part::Mean {
                let worth = |row: &Condition| self.worth_saying(&row.wells, column);
                if !self.rows.iter().any(worth) {
                    continue;
                }
                let shares: Vec<_> = self
                    .rows
                    .iter()
                    .map(|row| self.shares(&row.wells, column))
                    .collect();
                columns.extend(crate::off_scale_results::columns(at + 1, &label, &shares));
            } else if place.part == Part::Compare {
                let limits: Vec<_> = self
                    .rows
                    .iter()
                    .map(|row| self.compared_limit(row, column))
                    .collect();
                if limits.iter().any(Option::is_some) {
                    columns.push((
                        at + 1,
                        format!("{label} | {} | {LIMIT_HEADER}", self.how().header()),
                        limits.into_iter().map(limit_cell).collect(),
                    ));
                }
            }
        }
        columns
    }

    fn spread(&self, wells: &[usize], column: usize, style: NumberStyle) -> SummaryWork {
        explain_summary(&self.numbers(wells, column), &self.columns[column], style)
    }

    /// The table's columns that are shown: keywords the rows do not go by,
    /// and everything calculated.
    fn shown(&self) -> impl Iterator<Item = (usize, &ColumnRecord)> {
        let columns = self.table.columns.iter().enumerate();
        columns.filter(|(_, column)| match &column.value {
            _ if column.hidden => false,
            ColumnSpec::Keyword { name } => !self.conditions.by.iter().any(|by| same(by, name)),
            _ => true,
        })
    }

    /// Whether a column of the table is set against the control's.
    fn compares(&self, column: &ColumnRecord) -> bool {
        self.conditions
            .compare
            .as_ref()
            .is_some_and(|compare| compare.counts || !counts_cells(column))
    }

    fn places(&self) -> Vec<Place> {
        let place = |part, column| Place { part, column };
        let mut places = vec![place(Part::Condition, None); self.conditions.by.len()];
        if self.conditions.compare.is_some() {
            places.push(place(Part::Control, None));
        }
        for (at, column) in self.shown() {
            if matches!(column.value, ColumnSpec::Keyword { .. }) {
                places.push(place(Part::Keyword, Some(at)));
                continue;
            }
            places.extend([Part::Mean, Part::Sd, Part::N].map(|part| place(part, Some(at))));
            if self.compares(column) {
                places.push(place(Part::Compare, Some(at)));
            }
        }
        places
    }

    fn how(&self) -> How {
        self.conditions
            .compare
            .as_ref()
            .map(|compare| compare.how)
            .unwrap_or_default()
    }

    fn headers(&self, places: &[Place]) -> Vec<String> {
        let mut by = self.conditions.by.iter();
        let headers = places.iter().map(|place| {
            let label = place
                .column
                .map(|at| self.columns[at].label())
                .unwrap_or_default();
            match place.part {
                Part::Condition => by.next().cloned().unwrap_or_default(),
                Part::Control => "Control".to_owned(),
                Part::Keyword => label,
                Part::Mean => format!("{label} | Mean"),
                Part::Sd => format!("{label} | SD"),
                Part::N => format!("{label} | n"),
                Part::Compare => format!("{label} | {}", self.how().header()),
            }
        });
        headers.collect()
    }

    /// The values a keyword column has in these wells, each once.
    fn keyword(&self, wells: &[usize], column: usize) -> Cell {
        let mut values: Vec<&str> = Vec::new();
        for at in wells {
            if let Some(Value::Text(text)) = self.wells[*at].values.get(column)
                && !values.contains(&text.as_str())
            {
                values.push(text);
            }
        }
        let more = values.len().saturating_sub(MAX_VALUES);
        values.truncate(MAX_VALUES);
        match (values.is_empty(), more) {
            (true, _) => Cell::Empty,
            (false, 0) => Cell::Text(values.join(", ")),
            (false, more) => Cell::Text(format!("{} and {more} more", values.join(", "))),
        }
    }

    /// One row's cells.
    fn cells(
        &self,
        row: &Condition,
        places: &[Place],
        style: NumberStyle,
        no_ratio: &mut NoRatio,
    ) -> Vec<Cell> {
        let text = |value: Option<&String>| value.map_or(Cell::Empty, |value| Cell::Text(value.clone()));
        let mut held = row.holds.iter();
        // The working of the column the last cells were of.
        let mut last: Option<(usize, SummaryWork)> = None;
        let mut cells = Vec::with_capacity(places.len());
        for place in places {
            let cell = match (place.part, place.column) {
                (Part::Condition, _) => text(held.next().and_then(Option::as_ref)),
                (Part::Control, _) => text(row.control.as_ref().map(|(control, _)| control)),
                (Part::Keyword, Some(column)) => self.keyword(&row.wells, column),
                (part, Some(column)) => {
                    let work = match last.take() {
                        Some((at, work)) if at == column => work,
                        _ => self.spread(&row.wells, column, style),
                    };
                    let cell = match part {
                        Part::Mean => work.mean.as_ref().map(|(_, cell)| cell.clone()),
                        Part::Sd => work.sd.as_ref().map(|(_, cell)| cell.clone()),
                        Part::N => Some(Cell::Number {
                            value: work.count as f64,
                            text: work.count.to_string(),
                        }),
                        _ => self.compared(row, column, &work, style, no_ratio),
                    };
                    last = Some((column, work));
                    cell.unwrap_or(Cell::Empty)
                }
                (_, None) => Cell::Empty,
            };
            cells.push(cell);
        }
        cells
    }

    fn compared(
        &self,
        row: &Condition,
        column: usize,
        work: &SummaryWork,
        style: NumberStyle,
        no_ratio: &mut NoRatio,
    ) -> Option<Cell> {
        let (_, wells) = row.control.as_ref()?;
        let (mean, _) = work.mean.as_ref()?;
        let (control, _) = self.spread(wells, column, style).mean?;
        match against(self.how(), *mean, control) {
            Ok(value) => Some(compared(value, self.how(), &self.columns[column], style)),
            Err(why) => {
                no_ratio.entry((column, why)).or_default().push(row.label());
                None
            }
        }
    }

    /// What a reader should know of the rows as a whole.
    fn explain(&self, left_out: usize, problems: &mut Problems) {
        if left_out > 0 {
            problems.add(format!(
                "{left_out} {} {}, so {} in no row.",
                if left_out == 1 {
                    "sample holds no"
                } else {
                    "samples hold no"
                },
                self.conditions.by.join(" or "),
                if left_out == 1 { "it is" } else { "they are" },
            ));
        }
        let mut alone: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for row in &self.rows {
            if let Some((control, wells)) = &row.control
                && wells.is_empty()
            {
                alone.entry(control).or_default().push(row.label());
            }
        }
        for (control, rows) in alone {
            problems.add(format!(
                "No sample with {control} matches {} of the conditions, so {} nothing to be compared with: {}.",
                rows.len(),
                if rows.len() == 1 { "it has" } else { "they have" },
                some_of(&rows)
            ));
        }
        let mut calculated = self
            .shown()
            .filter(|(_, column)| !matches!(column.value, ColumnSpec::Keyword { .. }))
            .peekable();
        if self.conditions.compare.is_some()
            && calculated.peek().is_some()
            && !calculated.any(|(_, column)| self.compares(column))
        {
            problems.add(
                "The table has only counts and percentages, which are not compared with the control unless asked for."
                    .to_owned(),
            );
        }
        for (at, column) in self.shown() {
            let is_formula = matches!(column.value, ColumnSpec::Formula { .. });
            let text = |well: &Well| matches!(well.values.get(at), Some(Value::Text(_)));
            if is_formula && self.wells.iter().any(text) {
                problems.add(format!(
                    "The formula column {} gives text, which has no mean.",
                    self.columns[at].label()
                ));
            }
        }
    }

    /// Says which ratios are left out.
    fn explain_ratios(&self, no_ratio: &NoRatio, problems: &mut Problems) {
        for ((column, why), rows) in no_ratio {
            problems.add(format!(
                "{} has no ratio in {} of the conditions, because {}. Use the difference. They are: {}.",
                self.columns[*column].label(),
                rows.len(),
                why.because(),
                some_of(rows)
            ));
        }
    }

    /// The math of one number of a row, and `wells` the ones it is about.
    fn math(
        &self,
        row: &Condition,
        (column, part, of_control): (usize, Part, bool),
        run: &RunTable,
        style: NumberStyle,
    ) -> Result<Math, AppError> {
        let label = self.columns[column].label();
        let control = row.control.as_ref();
        let own = (row.label(), row.wells.as_slice());
        let (name, wells) = if of_control {
            let (control, wells) =
                control.ok_or_else(|| AppError::not_found("That condition has no control."))?;
            (self.control_label(row, control), wells.as_slice())
        } else {
            own
        };
        let mut math = Math {
            place: format!("{} · {name}", self.table.name),
            ..Math::default()
        };
        let open = |part: Part, control: bool| Open {
            command: "math.condition",
            args: json!({
                "id": run.id,
                "group": run.group,
                "samples": run.samples,
                "column": column,
                "part": part,
                "values": row.holds,
                "control": control,
            }),
        };
        if part == Part::Compare {
            let how = self.how();
            math.title = format!("{} of {label}", how.header());
            math.formula = match how {
                How::Ratio => "Mean of the condition ÷ mean of its control".into(),
                How::Difference => "Mean of the condition − mean of its control".into(),
            };
            let (control, wells) =
                control.ok_or_else(|| AppError::not_found("That condition has no control."))?;
            let mean = |wells: &[usize]| self.spread(wells, column, style).mean.map(|(mean, _)| mean);
            let (mean, base) = (mean(&row.wells), mean(wells));
            math.inputs.push(MathInput {
                name: format!("Mean of {name}"),
                value: mean.map(num),
                open: mean.map(|_| open(Part::Mean, false)),
            });
            math.inputs.push(MathInput {
                name: format!("Mean of the control, {}", self.control_label(row, control)),
                value: base.map(num),
                open: base.map(|_| open(Part::Mean, true)),
            });
            match (mean, base) {
                (Some(mean), Some(base)) => match against(how, mean, base) {
                    Ok(value) => {
                        let sign = if how == How::Ratio { "÷" } else { "−" };
                        math.steps.push(step(
                            how.header(),
                            format!("{} {sign} {}", num(mean), arg(base)),
                            value,
                        ));
                        math.result = Some(num(value));
                        let cell = compared(value, how, &self.columns[column], style);
                        rounded(&mut math, cell.text());
                    }
                    Err(why) => math.notes.push(format!(
                        "There is no ratio, because {}. Use the difference.",
                        why.because()
                    )),
                },
                (None, _) => math
                    .notes
                    .push("None of the condition's wells has a value.".into()),
                (_, None) => math.notes.push("None of the control's wells has a value.".into()),
            }
            if let Some(limit) = self.compared_limit(row, column) {
                math.notes.push(self.compare_says(row, column, limit));
            }
            math.notes.push(
                "It says how far apart the two means are, not whether the wells differ by chance.".into(),
            );
            return Ok(math);
        }

        for at in wells {
            let well = &self.wells[*at];
            let value = self.numbers(&[*at], column).first().copied();
            math.inputs.push(MathInput {
                name: well.name.clone(),
                value: value.map(num),
                open: value.map(|_| Open {
                    command: "math.table",
                    args: json!({ "id": run.id, "group": run.group, "sample": well.sample, "column": column }),
                }),
            });
        }
        let work = self.spread(wells, column, style);
        let shown = match part {
            Part::Mean | Part::Sd => {
                let is_mean = part == Part::Mean;
                math.title = format!("{} of {label}", if is_mean { "Mean" } else { "SD" });
                spread_steps(&mut math, &work, is_mean);
                if is_mean { work.mean } else { work.sd }
            }
            Part::N => {
                math.title = format!("Wells with a value of {label}");
                math.formula = "How many of the condition's wells have a value".into();
                math.result = Some(work.count.to_string());
                return Ok(math);
            }
            _ => return Err(AppError::invalid("That cell is not calculated.")),
        };
        match shown {
            Some((value, cell)) => {
                math.result = Some(num(value));
                rounded(&mut math, cell.text());
            }
            None if work.count == 0 => math.notes.push("None of the wells has a value.".into()),
            None => math
                .notes
                .push("One well has no spread, so this has no value.".into()),
        }
        if part == Part::Mean
            && let Some(share) = self.off_scale(wells, column)
        {
            math.notes.push(self.mean_says(wells, column, &share));
        }
        math.notes
            .push("The wells' values are used in full, not as the table rounds them.".into());
        Ok(math)
    }

    /// What a row's control is called: its value, and what it has in common
    /// with the row.
    fn control_label(&self, row: &Condition, control: &str) -> String {
        let Some(compare) = &self.conditions.compare else {
            return control.to_owned();
        };
        let within = self.conditions.within(compare);
        let by = self.conditions.by.iter().enumerate();
        let holds: Vec<Option<String>> = by
            .map(|(at, name)| match name {
                name if *name == compare.column => Some(control.to_owned()),
                _ if within.contains(&at) => row.holds[at].clone(),
                _ => None,
            })
            .collect();
        label(&holds)
    }
}

/// Whether a column says how many cells there are, as a number or a share.
fn counts_cells(column: &ColumnRecord) -> bool {
    matches!(&column.value, ColumnSpec::Statistic { stat, .. } if stat == "count" || stat.starts_with("freq_"))
}

fn conditions_of(table: &TableRecord) -> Result<&Conditions, AppError> {
    table
        .conditions
        .as_ref()
        .ok_or_else(|| AppError::invalid("That table has one row per sample, not one per condition."))
}

impl Session {
    /// What each of the samples holds. Also counts those that hold none of it.
    pub(crate) fn wells(
        &self,
        by: &[String],
        samples: &[u64],
        problems: &mut Problems,
    ) -> (Vec<Well>, usize) {
        let columns: Vec<ColumnRecord> = by.iter().map(|name| ColumnRecord::keyword(name)).collect();
        let columns: Vec<&ColumnRecord> = columns.iter().collect();
        let mut wells = Vec::with_capacity(samples.len());
        for &sample in samples {
            let (name, values, _) = self.table_row(sample, &columns, false, problems);
            let holds = values.into_iter().map(|value| match value {
                Value::Text(text) => Some(text.trim().to_owned()).filter(|text| !text.is_empty()),
                _ => None,
            });
            let well = Well {
                sample,
                name,
                holds: holds.collect(),
                values: Vec::new(),
                shares: Vec::new(),
            };
            if well.holds.iter().any(Option::is_some) {
                wells.push(well);
            }
        }
        let left_out = samples.len() - wells.len();
        (wells, left_out)
    }

    /// The wells a table by condition is made of: those that hold something
    /// and have at least one of the populations its columns name. A plate
    /// that is not gated would only add rows without a number. When no well
    /// has any, all stay, so that the table says what is missing.
    fn table_wells(
        &self,
        table: &TableRecord,
        by: &[String],
        samples: &[u64],
        problems: &mut Problems,
    ) -> (Vec<Well>, usize) {
        let (wells, left_out) = self.wells(by, samples, problems);
        let paths: BTreeSet<&[String]> = table
            .columns
            .iter()
            .filter_map(|column| match &column.value {
                ColumnSpec::Statistic { path, .. } => Some(path.as_slice()),
                _ => None,
            })
            .collect();
        let has_one = |well: &Well| {
            // A sample that cannot be read says so when its values are.
            self.sampled(well.sample).map_or(true, |sample| {
                paths.iter().any(|path| population_at(&sample, path).is_some())
            })
        };
        let (gated, ungated): (Vec<Well>, Vec<Well>) = wells.into_iter().partition(has_one);
        if gated.is_empty() || ungated.is_empty() {
            return (if gated.is_empty() { ungated } else { gated }, left_out);
        }
        let one = ungated.len() == 1;
        let mut line = format!(
            "{} {} none of the table's populations, so {} left out.",
            ungated.len(),
            if one { "sample has" } else { "samples have" },
            if one { "it is" } else { "they are" },
        );
        let rows: BTreeSet<&[Option<String>]> = gated.iter().map(|well| well.holds.as_slice()).collect();
        let mut gone: Vec<String> = Vec::new();
        for well in ungated
            .iter()
            .filter(|well| !rows.contains(well.holds.as_slice()))
        {
            let label = label(&well.holds);
            if !gone.contains(&label) {
                gone.push(label);
            }
        }
        if !gone.is_empty() {
            line.push_str(&format!(
                " {} no row for that reason: {}.",
                if gone.len() == 1 {
                    "1 condition has".to_owned()
                } else {
                    format!("{} conditions have", gone.len())
                },
                some_of(&gone)
            ));
        }
        problems.add(line);
        (gated, left_out)
    }

    /// Fills in the values of every column of the table for these samples,
    /// formulas included.
    fn well_values(
        &self,
        table: &TableRecord,
        samples: &[u64],
        problems: &mut Problems,
    ) -> Vec<(Vec<Value>, Shares)> {
        let definition = table.definition();
        let hidden = formula_problems(&definition, problems);
        let columns: Vec<&ColumnRecord> = table.columns.iter().collect();
        let (mut rows, shares): (Vec<Vec<Value>>, Vec<Shares>) = samples
            .iter()
            .map(|id| {
                let (_, values, shares) = self.table_row(*id, &columns, hidden, problems);
                (values, shares)
            })
            .unzip();
        formula::fill(&definition, &mut rows);
        rows.into_iter().zip(shares).collect()
    }

    fn results<'t>(
        &self,
        table: &'t TableRecord,
        samples: &[u64],
        problems: &mut Problems,
    ) -> Result<Results<'t>, AppError> {
        let conditions = conditions_of(table)?;
        let (mut wells, left_out) = self.table_wells(table, &conditions.by, samples, problems);
        // A formula may read the rows of samples that are in no condition.
        let mut values: BTreeMap<u64, (Vec<Value>, Shares)> =
            if formula::reads_other_rows(&table.definition()) {
                let rows = self.well_values(table, samples, problems);
                samples.iter().copied().zip(rows).collect()
            } else {
                let samples: Vec<u64> = wells.iter().map(|well| well.sample).collect();
                let rows = self.well_values(table, &samples, problems);
                samples.into_iter().zip(rows).collect()
            };
        for well in &mut wells {
            (well.values, well.shares) = values.remove(&well.sample).unwrap_or_default();
        }
        let results = Results::new(table, conditions, wells);
        results.explain(left_out, problems);
        Ok(results)
    }

    /// The preview of a table by condition.
    pub(crate) fn preview_conditions(
        &self,
        table: &TableRecord,
        samples: &[u64],
    ) -> Result<TablePreview, AppError> {
        let mut problems = Problems::default();
        let results = self.results(table, samples, &mut problems)?;
        let places = results.places();
        let shown = results.rows.len().min(PREVIEW_CONDITIONS);
        let mut no_ratio = NoRatio::new();
        let rows: Vec<PreviewRow> = results.rows[..shown]
            .iter()
            .map(|row| PreviewRow {
                sample: None,
                label: row.label(),
                cells: results
                    .cells(row, &places, NumberStyle::FlowJo, &mut no_ratio)
                    .iter()
                    .map(|cell| cell.text().to_owned())
                    .collect(),
                holds: Some(row.holds.clone()),
                marks: results.marks(row, &places),
            })
            .collect();
        results.explain_ratios(&no_ratio, &mut problems);
        Ok(TablePreview {
            headers: results.headers(&places),
            samples: samples.len(),
            cut: shown < results.rows.len(),
            problems: problems.finish(),
            places,
            off_scale: explain_marks(rows.iter().flat_map(|row| &row.marks)),
            rows,
        })
    }

    /// The math behind one number of a table by condition.
    pub fn condition_math(&self, arguments: &ConditionMathArgs) -> Result<Math, AppError> {
        let run = RunTable {
            id: arguments.id,
            group: arguments.group,
            samples: arguments.samples.clone(),
            path: None,
            summary_rows: None,
            layout: None,
            math: false,
        };
        let (table, samples) = self.table_and_samples(&run)?;
        let conditions = conditions_of(&table)?;
        let column = table
            .columns
            .get(arguments.column)
            .ok_or_else(|| AppError::not_found("The table has no such column."))?;
        if matches!(column.value, ColumnSpec::Keyword { .. }) {
            return Err(AppError::invalid(
                "That cell shows what the wells hold, which is not calculated.",
            ));
        }
        let mut problems = Problems::default();
        let (wells, _) = self.table_wells(&table, &conditions.by, &samples, &mut problems);
        let mut results = Results::new(&table, conditions, wells);
        let row = results
            .rows
            .iter()
            .position(|row| row.holds == arguments.values)
            .ok_or_else(|| AppError::not_found("The table has no row for that condition."))?;

        // Only the wells the number is about, unless a formula reads others.
        let about: BTreeSet<usize> = {
            let row = &results.rows[row];
            let control = row.control.iter().flat_map(|(_, wells)| wells);
            row.wells.iter().chain(control).copied().collect()
        };
        if matches!(column.value, ColumnSpec::Formula { .. }) {
            let all = formula::reads_other_rows(&table.definition());
            let needed: Vec<u64> = if all {
                samples
            } else {
                about.iter().map(|at| results.wells[*at].sample).collect()
            };
            let rows = self.well_values(&table, &needed, &mut problems);
            let mut values: BTreeMap<u64, (Vec<Value>, Shares)> = needed.into_iter().zip(rows).collect();
            for at in about {
                let well = &mut results.wells[at];
                (well.values, well.shares) = values.remove(&well.sample).unwrap_or_default();
            }
        } else {
            for at in about {
                let well = &mut results.wells[at];
                let (_, value, share) = self.table_row(well.sample, &[column], true, &mut problems);
                well.values = vec![Value::Missing; arguments.column];
                well.values.extend(value);
                well.shares = vec![None; arguments.column];
                well.shares.extend(share);
            }
        }
        let what = (arguments.column, arguments.part, arguments.control);
        results.math(&results.rows[row], what, &run, NumberStyle::FlowJo)
    }

    /// Writes a table by condition. Its numbers are written in full, since
    /// no table of FlowJo's has this shape. An Excel file has a second
    /// sheet with the wells behind the rows. Gives the rows and columns.
    pub(crate) fn export_conditions(
        &self,
        path: &Path,
        format: &Format,
        table: &TableRecord,
        samples: &[u64],
        run: &RunTable,
        problems: &mut Problems,
    ) -> Result<(u64, usize), AppError> {
        let results = self.results(table, samples, problems)?;
        let long = run.layout.as_deref() == Some("tableau");
        let mut no_ratio = NoRatio::new();
        let mut beside = Vec::new();
        let (header, rows) = if long {
            results.long(&mut no_ratio)
        } else {
            let places = results.places();
            let rows: Vec<Vec<Cell>> = results
                .rows
                .iter()
                .map(|row| results.cells(row, &places, NumberStyle::Full, &mut no_ratio))
                .collect();
            let header: Vec<Cell> = results.headers(&places).into_iter().map(Cell::Text).collect();
            beside = results.beside(&places);
            (header, rows)
        };
        results.explain_ratios(&no_ratio, problems);
        let write = |sink: &mut dyn TableSink| -> Result<(), AppError> {
            sink.write_row(&header).map_err(table_error)?;
            rows.iter()
                .try_for_each(|row| sink.write_row(row))
                .map_err(table_error)
        };
        let path = PathBuf::from(path);
        match format {
            Format::Csv => {
                let file = CsvFile::create(&path).map_err(table_error)?;
                let mut file = Beside::new(file, beside);
                write(&mut file)?;
                file.finish().map_err(table_error)?;
            }
            Format::Xlsx => {
                let file = XlsxFile::create(&path).map_err(table_error)?;
                let mut file = Beside::new(file, beside);
                write(&mut file)?;
                let mut file = file.inner;
                if !long {
                    results.write_wells(&mut file).map_err(table_error)?;
                }
                if run.math {
                    file = results.write_math(file, run)?;
                }
                file.finish().map_err(table_error)?;
            }
        }
        Ok((rows.len() as u64, header.len()))
    }
}

impl Results<'_> {
    /// One row per condition and calculated column, as Tableau wants it.
    fn long(&self, no_ratio: &mut NoRatio) -> (Vec<Cell>, Vec<Vec<Cell>>) {
        let places = self.places();
        let calculated =
            |place: &&Place| !matches!(place.part, Part::Condition | Part::Control | Part::Keyword);
        let attributes: Vec<Place> = places.iter().filter(|p| !calculated(p)).cloned().collect();
        let mut header: Vec<Cell> = self.headers(&attributes).into_iter().map(Cell::Text).collect();
        let names = [
            "Population",
            "Population Path",
            "Statistic",
            "Parameter",
            "Measure",
        ];
        header.extend(
            names
                .into_iter()
                .chain(["Mean", "SD", "n"])
                .map(|name| Cell::Text(name.into())),
        );
        if self.conditions.compare.is_some() {
            header.push(Cell::Text(self.how().header().into()));
        }
        // Always there, so that a data connection finds the same fields.
        header.extend([SHARE_HEADER, LIMIT_HEADER].map(|name| Cell::Text(name.into())));
        if self.conditions.compare.is_some() {
            header.push(Cell::Text(format!("{} | {LIMIT_HEADER}", self.how().header())));
        }
        unique_headers(&mut header);
        let mut rows = Vec::new();
        for row in &self.rows {
            let about = self.cells(row, &attributes, NumberStyle::Full, no_ratio);
            for (at, _) in self.shown() {
                let Some(measure) = measure_cells(&self.columns[at]) else {
                    continue;
                };
                let of_column: Vec<Place> = places
                    .iter()
                    .filter(calculated)
                    .filter(|place| place.column == Some(at))
                    .cloned()
                    .collect();
                let mut cells = about.clone();
                cells.extend(measure);
                cells.extend(self.cells(row, &of_column, NumberStyle::Full, no_ratio));
                let compared = usize::from(self.conditions.compare.is_some());
                // A measure that is not compared leaves that field empty.
                cells.resize(header.len() - 2 - compared, Cell::Empty);
                let share = self.shares(&row.wells, at);
                cells.push(share_cell(share.as_ref()));
                cells.push(limit_cell(share.and_then(|share| share.limit)));
                if compared == 1 {
                    let is_compared = of_column.iter().any(|place| place.part == Part::Compare);
                    cells.push(limit_cell(
                        is_compared.then(|| self.compared_limit(row, at)).flatten(),
                    ));
                }
                rows.push(cells);
            }
        }
        (header, rows)
    }

    /// The sheet `Wells`: what each well holds and its values, in the order
    /// of the rows they went into.
    fn write_wells(&self, file: &mut XlsxFile) -> Result<(), flowgo_table::TableError> {
        let shown: Vec<usize> = self.shown().map(|(at, _)| at).collect();
        let everyone: Vec<usize> = (0..self.wells.len()).collect();
        let marked = |column: usize| self.worth_saying(&everyone, column);
        let labels: Vec<String> = shown
            .iter()
            .flat_map(|at| {
                let label = self.columns[*at].label();
                let beside = [SHARE_HEADER, LIMIT_HEADER].map(|name| format!("{label} | {name}"));
                std::iter::once(label).chain(beside.into_iter().filter(|_| marked(*at)))
            })
            .collect();
        let mut header = vec![("Sample", 28.0)];
        header.extend(self.conditions.by.iter().map(|name| (name.as_str(), 16.0)));
        header.extend(labels.iter().map(|label| (label.as_str(), 20.0)));
        file.add_sheet("Wells", &header)?;
        for at in self.rows.iter().flat_map(|row| &row.wells) {
            let well = &self.wells[*at];
            let mut cells = vec![Cell::Text(well.name.clone())];
            let holds = well.holds.iter();
            cells.extend(holds.map(|value| value.clone().map_or(Cell::Empty, Cell::Text)));
            for column in &shown {
                cells.push(match well.values.get(*column) {
                    Some(Value::Number(value)) => {
                        written(*value, &self.columns[*column], NumberStyle::Full).0
                    }
                    Some(Value::Text(text)) => Cell::Text(text.clone()),
                    _ => Cell::Empty,
                });
                if marked(*column) {
                    let share = well.shares.get(*column).copied().flatten();
                    cells.push(share_cell(share.as_ref()));
                    cells.push(limit_cell(share.and_then(|share| share.limit)));
                }
            }
            file.write_sheet_row(&cells)?;
        }
        Ok(())
    }

    /// The sheet `Math`: the working of every mean, SD and comparison.
    fn write_math(&self, file: XlsxFile, run: &RunTable) -> Result<XlsxFile, AppError> {
        let mut sheet = MathSheet::start(file, "Condition", self.table, run)?;
        for row in &self.rows {
            for place in self.places() {
                let (part @ (Part::Mean | Part::Sd | Part::Compare), Some(column)) =
                    (place.part, place.column)
                else {
                    continue;
                };
                if part == Part::Compare && row.control.is_none() {
                    continue;
                }
                let mut math = self.math(row, (column, part, false), run, NumberStyle::Full)?;
                if part == Part::Sd {
                    // The wells are right above, with the mean.
                    math.inputs.clear();
                }
                let title = math.title.clone();
                sheet.number(&row.label(), column, &title, &math)?;
            }
        }
        sheet.into_file()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn some(values: &[&str]) -> Vec<Option<String>> {
        values
            .iter()
            .map(|value| (!value.is_empty()).then(|| (*value).to_owned()))
            .collect()
    }

    #[test]
    fn values_go_by_size_or_as_they_come() {
        let order = |values: &[&str]| levels(some(values).into_iter());
        assert_eq!(
            order(&["10", "", "0.5", "10", "100"]),
            some(&["0.5", "10", "100", ""])
        );
        assert_eq!(
            order(&["PE", "", "10", "APC", "PE"]),
            some(&["PE", "10", "APC", ""])
        );
    }

    #[test]
    fn conditions_are_checked() {
        let compare = |column: &str, within: Option<&[&str]>| Compare {
            column: column.into(),
            control: " IgG ".into(),
            controls: BTreeMap::new(),
            within: within.map(|names| names.iter().map(|name| (*name).to_owned()).collect()),
            how: How::Ratio,
            counts: false,
        };
        let by = |names: &[&str], compare: Option<Compare>| {
            checked(Some(Conditions {
                by: names.iter().map(|name| (*name).to_owned()).collect(),
                compare,
            }))
        };
        assert_eq!(by(&[], None).unwrap(), None);
        let stored = by(&[" Cells", "Stain"], Some(compare("stain", Some(&["cells"]))))
            .unwrap()
            .unwrap();
        assert_eq!(stored.by, ["Cells", "Stain"]);
        let stored = stored.compare.unwrap();
        assert_eq!(
            (stored.column.as_str(), stored.control.as_str()),
            ("Stain", "IgG")
        );
        assert_eq!(stored.within, Some(vec!["Cells".to_owned()]));
        for refused in [
            by(&["Cells", "cells"], None),
            by(&["Cells", ""], None),
            by(&["Cells"], Some(compare("Stain", None))),
            by(&["Cells", "Stain"], Some(compare("Stain", Some(&["Stain"])))),
            by(&["Cells", "Stain"], Some(compare("Stain", Some(&["Dose"])))),
        ] {
            assert!(refused.unwrap_err().message.ends_with('.'));
        }
    }

    #[test]
    fn a_ratio_needs_a_control_above_zero_and_a_mean_not_below() {
        assert_eq!(against(How::Ratio, 6.0, 2.0), Ok(3.0));
        assert_eq!(against(How::Ratio, 0.0, 2.0), Ok(0.0));
        assert_eq!(against(How::Ratio, 6.0, 0.0), Err(RatioGap::Control));
        assert_eq!(against(How::Ratio, 6.0, -2.0), Err(RatioGap::Control));
        assert_eq!(against(How::Ratio, -6.0, 2.0), Err(RatioGap::Mean));
        // Two means below zero would give a ratio above it.
        assert_eq!(against(How::Ratio, -6.0, -2.0), Err(RatioGap::Control));
        assert_eq!(against(How::Difference, -6.0, 2.0), Ok(-8.0));
    }
}
